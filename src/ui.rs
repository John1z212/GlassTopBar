use crate::audio::{AudioDevice, AudioRead, VolumeState};
use crate::config::AppConfig;
use crate::i18n::{self, Lang};
use crate::lyrics::{LyricStatus, TrackLyrics};
use crate::media::{MediaCommand, MediaInfo};
use crate::notifications::NotifBanner;
use crate::perf::HardwareProfile;
use crate::config::{BAR_PILLS, BAR_STYLES};
use crate::update::{Offer, Step};
use crate::renderer::{DecodedArt, NativeRenderer, Rgba, TextAlign, TextEdge};
use crate::system::SystemStats;
use crate::textedit::{EditKey, TextEdit};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[path = "studio.rs"]
mod studio;
use studio::FontList;

pub const CANVAS_W: f32 = 640.0;
pub const CANVAS_H: f32 = 460.0;
/// Top of the Island in its canvas.
pub const CAPSULE_Y: f32 = 12.0;
/// Size of the whole Top Bar (`AppConfig::bar_size`).
pub const BAR_SIZE_MIN: f32 = 0.8;
pub const BAR_SIZE_MAX: f32 = 1.1;
/// Top Bar: free space kept between the collapsed Island and the pills beside it.
const BAR_ISLAND_GAP: f32 = 12.0;
/// Top Bar split looks: room between a block's side and the pill next to it.
const BAR_BLOCK_INSET: f32 = 10.0;
/// Top Bar split looks: the Island's fixed width ("soft" look: its own).
const BAR_MUSIC_W: f32 = 320.0;
const BAR_MUSIC_W_SOFT: f32 = 310.0;
/// Top Bar "soft" look: radius of the blocks' bottom corners.
const BAR_SOFT_RADIUS: f32 = 16.0;
/// Top Bar split looks: how fast a block slides to its new length (per second).
const BAR_BLOCK_SPRING: f32 = 16.0;
/// Indexes into `config::BAR_PILLS`.
const P_TRAY: usize = 0;
const P_BT: usize = 1;
const P_WIFI: usize = 2;
const P_BAT: usize = 3;
const P_DATE: usize = 4;
const P_CLOCK: usize = 5;
const P_KBD: usize = 6;
const P_BIN: usize = 7;
const P_RAM: usize = 8;
const P_CPU: usize = 9;
const P_GPU: usize = 10;
const P_DOTS: usize = 11;
const P_TITLE: usize = 12;
const P_MUSIC: usize = crate::config::PILL_MUSIC;
const P_UPDATE: usize = crate::config::PILL_UPDATE;
/// Height of the microphone row under the volume row in the media popup.
const MIC_ROW_DIP: f32 = 34.0;
/// The audio device list starts this much closer to the volume / mic sliders above it.
const PICKER_PULL_UP: f32 = 10.0;

/// Concave curve (DIPs) where a "soft" Top Bar block leaves the screen's top edge.
pub const SOFT_FLARE: f32 = 12.0;

/// One glass block of a split Top Bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarBlock {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Corner radius; the sides against a screen edge are square.
    pub r: f32,
    pub edge_l: bool,
    pub edge_r: bool,
    pub edge_top: bool,
    /// Curves out into the screen's top edge (the "soft" look).
    pub soft: bool,
    /// One DIP in the block's units (1 in DIPs, the DPI scale in pixels).
    pub unit: f32,
}

impl Default for BarBlock {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, w: 0.0, h: 0.0, r: 0.0, edge_l: false, edge_r: false, edge_top: false, soft: false, unit: 1.0 }
    }
}

impl BarBlock {
    /// The same block moved right by `dx` DIPs, in units `k` times a DIP.
    pub fn placed(&self, dx: f32, k: f32) -> Self {
        Self {
            x: (self.x + dx) * k,
            y: self.y * k,
            w: self.w * k,
            h: self.h * k,
            r: self.r * k,
            unit: self.unit * k,
            ..*self
        }
    }

    /// The rounded rect (x, y, w, h) that the screen edges cut down to this block: it reaches its
    /// radius past each side against an edge, so those corners are square.
    pub fn rounded(&self) -> (f32, f32, f32, f32) {
        let l = if self.edge_l { self.r } else { 0.0 };
        let rr = if self.edge_r { self.r } else { 0.0 };
        let t = if self.edge_top { self.r } else { 0.0 };
        (self.x - l, self.y - t, self.w + l + rr, self.h + t)
    }

    /// The middle block taking in the Island as it opens out of the bar and closes: its corners
    /// turn into the Island's (`cap`, radius `cap_r`) as that grows past its pill's height.
    fn grown_over(&self, cap: RectF, cap_r: f32, pill_h: f32) -> Self {
        let t = ((cap.h - pill_h) / 28.0).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let (x0, x1) = (self.x.min(cap.x), (self.x + self.w).max(cap.x + cap.w));
        let (y0, y1) = (self.y.min(cap.y), (self.y + self.h).max(cap.y + cap.h));
        Self { x: x0, y: y0, w: x1 - x0, h: y1 - y0, r: self.r + (cap_r - self.r) * t, ..*self }
    }

    /// The part of this block that `other`, its shape in another frame, covers too.
    pub fn inside_both(&self, other: &Self) -> Self {
        let (x0, x1) = (self.x.max(other.x), (self.x + self.w).min(other.x + other.w));
        let (y0, y1) = (self.y.max(other.y), (self.y + self.h).min(other.y + other.h));
        Self { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0), r: self.r.max(other.r), ..*self }
    }
}

/// A popup blur panel: rect with corner radius (x, y, w, h, r), and opacity.
type PanelReq = ((f32, f32, f32, f32, f32), f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StudioTab {
    General,
    Look,
    Bar,
    Music,
    Alerts,
    Perf,
}

#[derive(Clone, Debug)]
pub enum SystemHudKind {
    CapsLock(bool),
    NumLock(bool),
    Brightness(u8),
    DeviceConnected(String),
    DeviceDisconnected(String),
    FocusComplete,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExpandedPanel {
    Media,
    Focus,
    Shelf,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldId {
    TargetFps,
    AnimSpeed,
    LyricsTransSpeed,
    LyricsOffset,
    LyricsBtOffset,
    FontScale,
    FontWeight,
    GlassOpacity,
    Specular,
    Shadow,
    HoverDelay,
    AutoCollapse,
    NotifDuration,
    IslandScale,
    BarSize,
    TextColor,
    AccentColor,
    ToneColor,
    ToneStrength,
    ToneLight,
    ArtStrength,
    LookCode,
    FontSearch,
}

fn is_color(field: FieldId) -> bool {
    matches!(field, FieldId::TextColor | FieldId::AccentColor | FieldId::ToneColor)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SliderId {
    Seek,
    Volume,
    AnimSpeed,
    LyricsTransSpeed,
    LyricsOffset,
    LyricsBtOffset,
    FontScale,
    FontWeight,
    GlassOpacity,
    Specular,
    Shadow,
    HoverDelay,
    AutoCollapse,
    NotifDuration,
    IslandScale,
    BarSize,
    MicVolume,
    TextHue,
    AccentHue,
    ToneHue,
    ToneStrength,
    ToneLight,
    ArtStrength,
    /// The open colour's saturation and brightness (both axes of its plane)
    Shade,
    FontScroll,
}

/// Size (DIP) of the playing app's icon next to its name.
pub const MEDIA_ICON: f32 = 13.0;

/// Top Bar widget popups (besides the calendar). They open on hover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPop {
    Trash,
    Kbd,
    Bluetooth,
    Wifi,
    SysMon,
    Tray,
    /// Who uses the camera / microphone (the privacy dots).
    Privacy,
    /// A newer version
    Update,
}

impl BarPop {
    const ALL: [BarPop; 8] = [
        BarPop::Trash,
        BarPop::Kbd,
        BarPop::Bluetooth,
        BarPop::Wifi,
        BarPop::SysMon,
        BarPop::Tray,
        BarPop::Privacy,
        BarPop::Update,
    ];

    fn idx(self) -> usize {
        self as usize
    }

    /// Its pill's name in `AppConfig::click_pills`.
    fn key(self) -> &'static str {
        match self {
            BarPop::Trash => "bin",
            BarPop::Kbd => "keyboard",
            BarPop::Bluetooth => "bluetooth",
            BarPop::Wifi => "wifi",
            BarPop::SysMon => "sysmon",
            BarPop::Tray => "tray",
            BarPop::Privacy => "privacy",
            BarPop::Update => "update",
        }
    }
}

#[derive(Clone, Debug)]
pub enum WidgetAction {
    /// Top Bar RAM / CPU pill
    OpenTaskManager,
    /// Top Bar Bluetooth / Wi-Fi pill: open or close its popup
    BarPopToggle(BarPop),
    /// Open / close the calendar (a click on the date when hovering doesn't open it).
    CalToggle,
    OpenRecycleBin,
    /// Recycle Bin popup: the first click arms it, the second within 3 s empties the bin.
    EmptyRecycleBin,
    /// Keyboard language pill: switch to the next installed layout (like Win + Space).
    KbdNext,
    /// Keyboard language popup: switch to this layout.
    KbdSelect(isize),
    OpenKbdSettings,
    WifiRescan,
    OpenBtSettings,
    /// Bluetooth popup: the on / off switch
    ToggleBt,
    /// System Monitor: end the app in this row (first click arms, second ends)
    EndApp(usize),
    /// System Monitor: never list this app again / list it again
    HideApp(usize),
    UnhideApp(usize),
    /// System Monitor: show the hidden apps (to unhide them)
    ToggleShowHidden,
    /// Wi-Fi popup: a network row (click = join; right click = menu)
    WifiRow(usize),
    /// Wi-Fi popup: right-click menu item (`WIFI_MENU_*`)
    WifiMenu(u8),
    WifiPwFocus,
    WifiPwShow,
    WifiPwConnect,
    OpenWifiSettings,
    /// Top Bar tray popup: an app's icon (key from the tray host)
    TrayIcon(u64),
    /// Calendar: show this day's reminders (and add new ones to it)
    CalPickDay(i32, u32, u32),
    /// Calendar: focus the reminder input
    RemFocus,
    /// Calendar: add what is typed in the reminder input
    RemAdd,
    /// Calendar: delete a reminder
    RemDelete(u64),
    CalPrevMonth,
    CalNextMonth,
    CalThisMonth,
    MediaPrev,
    MediaToggle,
    MediaNext,
    MediaSwitch,
    /// Hide the app playing now from the island: the first click arms it, the second within 3 s
    /// does it (Settings Studio lists the hidden apps and brings them back).
    HideMedia,
    UnhideMedia(usize),
    ActivateMediaSource,
    ToggleMute,
    ToggleAudioPicker,
    SelectAudioDevice(String),
    OpenStudio,
    CloseStudio,
    CollapseAll,
    SelectTab(StudioTab),
    TrimRam,
    ResetConfig,
    SetTargetFpsAuto,
    SetMemoryMode(&'static str),
    SetFontSharpness(&'static str),
    SetFontFamily(String),
    /// Open / close the list of fonts, and the plane of shades under a colour.
    ToggleFonts,
    ToggleShades(FieldId),
    SetGlassPreset(&'static str),
    Look(LookAct),
    /// Top Bar look (one of `config::BAR_STYLES`).
    SetBarStyle(&'static str),
    /// A Top Bar pill's popup opens on hover / on a click (its name in `click_pills`).
    ToggleClickOpen(&'static str),
    /// Press on a pill of the order row (index into `config::BAR_PILLS`)
    BarOrderDrag(usize),
    SetAccent(&'static str),
    SetTextColor(&'static str),
    SetTone(&'static str),
    SetDateFormat(&'static str),
    Update(UpdateAct),
    /// Flip one on / off setting that needs nothing but being saved.
    Toggle(fn(&mut AppConfig) -> &mut bool),
    ToggleLyrics,
    ToggleLyricsIcon,
    SetLyricsIdleLines(u8),
    ToggleLyricsDynamicWidth,
    SetLyricsAlign(&'static str),
    SetLyricsTransition(&'static str),
    ToggleAutoBtLyricsOffset,
    NudgeSongLyricOffset(f32),
    ResetSongLyricOffset,
    SetVisualizerStyle(&'static str),
    SetProgressStyle(&'static str),
    ToggleCtrlClickThrough,
    /// Locks the PC.
    LockPc,
    /// Shut the PC down (`false`) or restart it (`true`): the first click arms it, a second one
    /// within 3 s does it.
    Power(bool),
    ToggleMicMute,
    SelectExpandedPanel(ExpandedPanel),
    FocusToggleRun,
    FocusReset,
    FocusSetMinutes(u32),
    ShelfOpenFile(usize),
    SelectAudioInput(String),
    ShelfDragFile(usize),
    ShelfRemoveFile(usize),
    ShelfClearAll,
    OpenNotif,
    DismissNotif,
    ToggleGhostMode,
    ToggleStartWithWindows,
    SetLanguage(&'static str),
    FocusField(FieldId),
    DragSlider {
        id: SliderId,
        min: f32,
        max: f32,
    },
}

/// A click about a newer version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAct {
    Now,
    /// Never this version again.
    Skip,
    /// Not until the app starts again.
    Later,
    /// The page that tells what is new.
    Page,
    Check,
    /// Look for one by itself, or not.
    Auto,
}

struct HitItem {
    rect: RectF,
    action: WidgetAction,
}

pub enum UiEffect {
    SaveConfig,
    /// A look's code to / from the clipboard
    CopyLook(String),
    PasteLook,
    /// Text of the box being typed in to / from the clipboard
    CopyText(String),
    PasteText,
    SetFocusable(bool),
    MediaCmd(MediaCommand),
    SetVolume(u32),
    AdjustVolume(i32),
    ToggleMute,
    /// Re-read the sound devices and the default microphone volume.
    RefreshAudio,
    SetAudioOutputDevice(String),
    SetAudioInputDevice(String),
    #[allow(dead_code)]
    ApplyGhostMode(bool),
    ApplyStartWithWindows(bool),
    ActivateNotification(Box<NotifBanner>),
    ActivateMediaSource,
    OpenFilePath(String),
    StartFileDragOut(String),
    TrimRam,
    /// Trim RAM button: always a full trim, even with music playing.
    TrimRamNow,
    ResetConfig,
    SetMicVolume(u32),
    ToggleMicMute,
    /// Lock the PC (Top Bar mode lock button).
    LockWorkstation,
    /// Shut the PC down, or restart it (`true`).
    Power(bool),
    OpenRecycleBin,
    EmptyRecycleBin,
    Update(crate::update::Cmd),
    /// Switch the window in front to this keyboard layout.
    SetKbdLayout(isize),
    WifiRescan,
    /// Open a Windows Settings / shell URI (`ms-settings:bluetooth`, ...)
    OpenSettings(&'static str),
    /// End every process of an app (System Monitor)
    EndApp(Vec<u32>),
    /// Which Top Bar popup's data the widget reader should keep fresh (`widgets::WANT_*`)
    WidgetWant(u8),
    WifiCmd(crate::widgets::WifiCmd),
    /// Turn the Bluetooth radio on / off
    SetBluetooth(bool),
    /// Click on a tray icon: (key, 0 left / 1 right / 2 double)
    TrayClick(u64, u8),
}

/// A click in the saved looks' card (an index = which look).
#[derive(Clone, Copy, Debug)]
pub enum LookAct {
    Use(usize),
    Delete(usize),
    Add,
    /// Save what was changed since switching to a look / switch to it again
    Update,
    Revert,
    Undo,
    Copy,
    Paste,
}

/// What the last click there came to (index into `i18n::Strings::look_notes`).
#[derive(Clone, Copy)]
enum LookNote {
    Saved,
    Already,
    Used,
    Updated,
    Deleted,
    FromCode,
    Reverted,
    Copied,
    BadCode,
    Empty,
}

/// How things were before the last change to the looks.
struct LookUndo {
    look: crate::look::Look,
    glass_saved: std::collections::BTreeMap<String, crate::config::GlassValues>,
    looks: Vec<crate::look::Look>,
    sel: usize,
    /// The look right after it: undo is offered only until something else is changed.
    after: crate::look::Look,
    what: LookNote,
}

#[derive(Default)]
struct IdleTextMetrics {
    focus_str: Option<String>,
    focus_w: f32,
    clk_str: Option<String>,
    clk_w: f32,
    bat_str: Option<String>,
    bat_txt_w: f32,
    bat_w: f32,
    sys_str: Option<String>,
    sys_w: f32,
    priv_w: f32,
    right_total: f32,
    /// Top Bar: "title · artist" shown next to the album art when there are no lyrics.
    title_str: Option<String>,
    artist_str: Option<String>,
    /// Width of the title alone / of the whole "title · artist" line / shown (clipped) width.
    title_tw: f32,
    title_content_w: f32,
    title_w: f32,
    /// The line is wider than its slot: it scrolls (marquee) while playing.
    title_overflow: bool,
}

/// Blank space between the end of a scrolling "title · artist" line and its next loop (DIPs).
const TITLE_LOOP_GAP: f32 = 40.0;

/// Top Bar pills: widths measured once per font/language so ticking values never resize a pill.
#[derive(Clone, Copy, Default)]
struct BarFixedW {
    digit_w: f32,
    colon_w: f32,
    time_w: f32,
    date_w: f32,
    pct_w: f32,
    lbl_w: f32,
    val_w: f32,
}

#[derive(Clone, Default)]
struct WrappedBlock {
    lines: Vec<String>,
    widths: Vec<f32>,
    fit_sz: f32,
}

pub struct UiState {
    pub config: AppConfig,
    pub hardware: HardwareProfile,
    /// Current display: width, height (physical px), scale %.
    pub display_info: (i32, i32, u32),
    /// Installed keyboard layouts and the one the window in front uses (Top Bar pill).
    pub kbd_layouts: Vec<crate::widgets::KbdLayout>,
    pub kbd_current: isize,
    pub media: MediaInfo,
    pub lyrics: TrackLyrics,
    pub volume: VolumeState,
    /// Default microphone volume (`None` when there is no recording device).
    pub mic: Option<VolumeState>,
    pub audio_devices: Vec<AudioDevice>,
    /// Microphones (capture endpoints) listed under the audio output picker.
    pub audio_inputs: Vec<AudioDevice>,
    /// Visible area of the scrollable output/input device list (wheel target).
    picker_list_rect: Option<RectF>,
    /// File Shelf: row pressed (index, x, y) — drag it out, or release to open it.
    shelf_press: Option<(usize, f32, f32)>,
    pub stats: SystemStats,

    pub expanded: bool,
    pub settings_open: bool,
    pub audio_picker_open: bool,
    /// Media popup was open last tick (the audio output list opens with it by default).
    media_popup_was_open: bool,
    /// The media popup has its lyric box (see `sync_lyric_room`).
    lyric_room: bool,
    pub picker_scroll_y: f32,
    pub picker_max_scroll: f32,
    pub studio_tab: StudioTab,
    pub hovered: bool,
    pub hover_open_at: Option<Instant>,
    pub collapse_at: Option<Instant>,
    pub volume_hud_until: Option<Instant>,
    pub active_notif: Option<NotifBanner>,
    pub notif_until: Option<Instant>,
    pub idle_trim_at: Option<Instant>,
    /// The window is shown (not hidden from the tray menu or by a full-screen app).
    pub on_screen: bool,
    /// Shown again and not drawn since.
    shown_again: bool,

    // Animated spring values (logical px)
    pub cur_w: f32,
    pub cur_h: f32,
    pub cur_r: f32,
    pub cur_x: f32,
    pub eq_phase: f32,
    pub wavy_phase: f32,
    pub spectrum_bands: [f32; 5],
    pub spectrum_beat: f32,
    viz_smooth: [f32; 4],
    viz_live_seen: f32,
    pub ctrl_passthrough: bool,
    /// Top Bar mode (Windows): the collapsed Island melts into the full-width bar bubble.
    pub bar_mode: bool,
    /// Top Bar bubble in Island canvas DIPs (set by the Windows shell while the bar is on).
    pub bar_rect: Option<RectF>,
    /// The strip of the screen the bar is in (its top and side edges), Island canvas DIPs.
    pub bar_edges: Option<RectF>,
    /// Notification shown as a chip at the right end of the Top Bar (kept while it slides out).
    notif_chip: Option<NotifBanner>,
    /// Decoded app logo of the chip's notification (banner id, logo).
    notif_icon: Option<(u64, Option<DecodedArt>)>,
    notif_chip_t: f32,
    notif_chip_hover: bool,
    notif_chip_rect: Option<RectF>,
    /// Where the notification card rests (Island canvas DIPs).
    notif_home: Option<RectF>,
    /// Time the card still has to show, while an open popup has its place.
    notif_paused: Option<std::time::Duration>,
    /// Top Bar: the RAM + CPU pills (Island canvas DIPs).
    bar_sys_rect: Option<RectF>,
    /// Top Bar: each RAM / CPU / GPU pill shown.
    bar_sys_rects: [Option<RectF>; 3],
    /// Area the notification card covered, cleared for a few frames after it moves / closes.
    notif_last_area: Option<RectF>,
    notif_tail: u8,
    notif_chip_w: (u64, f32),
    /// Top Bar: left edge of the right-side clock/date/battery pills (canvas DIPs).
    /// Top Bar: widest the collapsed Island may be between the pills on both sides.
    bar_island_room: f32,
    /// Top Bar in blocks, the Island in the middle one: it is opening, open or closing, and the
    /// block itself grows into it (its glass is the Island's).
    island_out: bool,
    /// Top Bar: where the Island's middle is (canvas DIPs).
    bar_island_cx: f32,
    /// Top Bar split looks: the glass blocks as drawn (left group, middle, right group), and when
    /// the last sliding step was.
    bar_block_cur: [Option<BarBlock>; 3],
    /// The middle block as it is without the Island grown out of it.
    bar_middle: Option<BarBlock>,
    bar_block_at: Option<Instant>,
    /// The frame just drawn found something out that shows in the next one only.
    draw_again: bool,
    /// Top Bar pills: fixed widths (per font/language) and repaint bookkeeping.
    bar_fixed: (u64, BarFixedW),
    /// Per pill group (right-side pills, RAM/CPU/GPU, active app): what it shows, and where.
    bar_blocks_sig: [u64; 3],
    /// Blur panel per caller (calendar, bar popup, notification card):
    /// this frame's request (rect, opacity), applied once at the end of the frame.
    panel_req: [Option<PanelReq>; 3],
    panel_asked: [bool; 3],
    bar_group_area: [Option<RectF>; 3],
    bar_repaint: RepaintArea,
    /// Top Bar: start of the current "title · artist" marquee cycle.
    title_marquee_t0: Instant,
    /// Top Bar calendar popup (hover the date pill).
    bar_date_rect: Option<RectF>,
    cal_hover: bool,
    cal_open: bool,
    cal_open_at: Option<Instant>,
    cal_close_at: Option<Instant>,
    cal_t: f32,
    /// Month shown (`None` = current month).
    cal_view: Option<(i32, u32)>,
    /// Current on-screen rect of the popup (hit-testing).
    cal_rect: Option<RectF>,
    cal_last_area: Option<RectF>,
    cal_tail: u8,
    pub system_hud: Option<(SystemHudKind, Instant)>,
    pub expanded_panel: ExpandedPanel,
    pub focus_total_secs: u32,
    pub focus_rem_secs: u32,
    pub focus_running: bool,
    pub focus_last_tick: Instant,
    pub idle_measured_w: f32,
    idle_width_sig: u64,
    idle_metrics: IdleTextMetrics,

    // Playback position smooth monotonic clock
    pub display_pos_secs: f64,
    pub last_pos_tick: Instant,
    smtc_anchor: Option<(f64, Instant)>,
    pub seek_hold_until: Option<Instant>,

    // Live synced lyric pill animation & marquee state
    lyric_line_idx: Option<usize>,
    lyric_cur_text: String,
    lyric_prev_text: String,
    lyric_is_real: bool,
    lyric_anim: f32,
    lyric_line_started_at: Instant,
    lyric_cur_w: f32,
    lyric_prev_w: f32,
    lyric_prev_scroll_px: f32,
    lyric_overflow_px: f32,
    lyric_scroll_px: f32,
    lyric_pill_measured_w: f32,
    lyric_pill_w_sig: u64,
    lyric_prev_sublines: u8,
    lyric_active_sublines: u8,
    lyric_next_sublines: u8,
    lyric_cache_prev2: WrappedBlock,
    lyric_cache_prev: WrappedBlock,
    lyric_cache_cur: WrappedBlock,
    lyric_cache_next: WrappedBlock,
    lyric_cache_prev_anim: WrappedBlock,
    lyric_fixed_col_w: f32,
    lyric_fixed_h: f32,
    lyric_fixed_song_key: String,
    title_marquee_secs: f32,
    title_has_overflow: bool,
    /// Icon of the app playing: what it was looked up for (session id, size in pixels), its PNG
    /// until it is decoded, and the decoded one.
    pub media_icon_for: (String, i32),
    pub media_icon_png: Option<std::sync::Arc<Vec<u8>>>,
    pub media_icon: Option<DecodedArt>,
    np_badge_w_sig: u64,
    np_badge_w: f32,
    np_title_w_sig: u64,
    np_title_w: f32,
    np_artist_w_sig: u64,
    np_artist_w: f32,
    fb_lyr_w_sig: u64,
    fb_lyr_w: f32,
    exp_lyr_sig: u64,
    exp_lyr_prev2: WrappedBlock,
    exp_lyr_prev: WrappedBlock,
    exp_lyr_cur: WrappedBlock,
    exp_lyr_next: WrappedBlock,
    exp_lyr_intro: WrappedBlock,

    // Interaction state
    pub mouse_x: f32,
    pub mouse_y: f32,
    /// Wheel/touchpad gesture state: accumulated delta toward the next page/month step, the
    /// time of the last wheel event, whether this gesture already flipped a page, and the
    /// remainder toward the next volume point.
    wheel_acc: i32,
    wheel_last: Option<Instant>,
    wheel_flipped: bool,
    wheel_vol_acc: i32,
    // Top Bar widgets: Recycle Bin / Bluetooth / Wi-Fi / System Monitor pills and popup
    pub bar_data: crate::widgets::WidgetData,
    bar_pills: [Option<RectF>; 8],
    update: crate::update::News,
    /// The newer version put off until the next start.
    update_later: Option<String>,
    /// Top Bar: the tray (hidden icons) button
    bar_tray_rect: Option<RectF>,
    /// Top Bar: the window in front (title + app icon), and its decoded icon (by app)
    active_win: Option<crate::widgets::ActiveWindow>,
    active_icon: Option<(String, Option<DecodedArt>)>,
    /// Left edge of the collapsed Island in the bar (the title label stops before it)
    bar_island_left: Option<f32>,
    /// Top Bar tray popup: icons, decoded images (by icon id), last click (double-click)
    tray_items: Vec<crate::widgets::TrayItem>,
    tray_art: std::collections::HashMap<u64, Option<DecodedArt>>,
    tray_last_click: Option<(u64, Instant)>,
    /// A tray icon pressed (key, right button): its app hears the click on release, as from
    /// Windows' tray. A menu opened while the button is still down closes when it is let go.
    tray_press: Option<(u64, bool)>,
    bar_pop: Option<BarPop>,
    pop_open: bool,
    pop_pending: Option<(BarPop, Instant)>,
    pop_close_at: Option<Instant>,
    /// The cursor left a Top Bar pill toward its open popup (`aim_step`), and the calendar's.
    pop_aim: Option<HoverAim>,
    cal_aim: Option<HoverAim>,
    /// `cal_close_at` was set by an aim running out (cleared when the cursor gets back in).
    cal_aim_close: bool,
    /// The cursor is on its way to the calendar right now: pills it passes over don't open.
    cal_aiming: bool,
    /// A tray icon's menu was opened (right click) at this time: the tray popup stays open while
    /// the mouse is on that menu, until it comes back or another window takes the foreground.
    tray_menu_at: Option<Instant>,
    /// Bluetooth switch clicked: the state it shows until the radio gets there.
    bt_pending: Option<(bool, Instant)>,
    /// Rects drawn differently under the cursor that aren't hit targets (popup rows...): moving
    /// within one of them, or within a hit target, changes nothing on screen.
    hover_zones: Vec<RectF>,
    pop_t: f32,
    pop_rect: Option<RectF>,
    pop_tail: u8,
    pop_last_area: Option<RectF>,
    pop_want: u8,
    pop_end_confirm: Option<(String, Instant)>,
    bin_empty_confirm: Option<Instant>,
    /// Media app (session id) whose Hide button was clicked once, and when.
    media_hide_confirm: Option<(String, Instant)>,
    /// Shut down (`false`) / restart (`true`) button clicked once, and when.
    power_confirm: Option<(bool, Instant)>,
    hist_cpu: Vec<f32>,
    hist_ram: Vec<f32>,
    hist_gpu: Vec<f32>,
    hist_disk: Vec<f32>,
    hist_net: Vec<f32>,
    /// System Monitor rows (hidden apps left out; frozen while the cursor is over the list)
    sysmon_rows: Vec<crate::widgets::AppUsage>,
    pop_apps_rect: Option<RectF>,
    sysmon_show_hidden: bool,
    app_icons: std::collections::HashMap<String, Option<DecodedArt>>,
    // Wi-Fi popup: password entry for a new network, right-click menu (ssid, x, y in the popup)
    wifi_pw_for: Option<String>,
    wifi_pw: String,
    wifi_pw_focused: bool,
    wifi_pw_show: bool,
    wifi_menu: Option<(String, f32, f32)>,
    /// Tallest popup that fits the window under the bar
    pop_max_h: f32,
    // Calendar reminders (typed as "call mum 6pm", stored in data/reminders.json)
    reminders: Vec<crate::reminders::Reminder>,
    rem_input: String,
    rem_focused: bool,
    rem_next_at: Option<Instant>,
    cal_sel: Option<(i32, u32, u32)>,
    /// Reminder list: scroll position, where it is gliding to, and the furthest it goes.
    rem_scroll: f32,
    rem_scroll_to: f32,
    rem_scroll_max: f32,
    /// Bring the picked day to the top of the list at the next draw (none picked: the list starts over).
    rem_show_day: bool,
    /// The calendar popup's left side, where the wheel scrolls the list.
    rem_panel: Option<RectF>,
    pub active_slider: Option<(SliderId, RectF, f32, f32)>,
    /// Order row in the settings: the pill held, whether the order changed, where the row is
    order_drag: Option<usize>,
    order_moved: bool,
    /// Order row: where each side's pills are (left, middle, right), where each pill is drawn
    /// (relative to the row) while it slides to its place, and the last sliding step.
    order_zones: [RectF; 3],
    order_anim: [Option<(f32, f32)>; BAR_PILLS.len()],
    order_anim_at: Option<Instant>,
    look_undo: Option<LookUndo>,
    /// Shown until the next click
    look_note: Option<LookNote>,
    pub focused_field: Option<FieldId>,
    edit: TextEdit,
    /// What was in the box before, for Esc.
    edit_was: String,
    /// Where its characters start (window DIPs) as last drawn, and since when the cursor shows.
    edit_stops: Vec<f32>,
    edit_at: Instant,
    /// The mouse is selecting in it.
    edit_drag: bool,
    /// The colour last picked by hue / shade, as hue, saturation, brightness: its hex code alone
    /// forgets the hue of a black or white.
    picked: (FieldId, [f32; 3]),
    /// The colour whose plane of shades is open, and where that is drawn.
    shades_open: Option<FieldId>,
    shades_rect: RectF,
    /// One of those two just opened: scroll it into view.
    reveal: bool,
    /// The open list of fonts (dropped when it closes).
    fonts: Option<FontList>,
    pub scroll_y: f32,
    pub max_scroll: f32,


    // Decoded GPU album artwork cache
    pub art_id: u64,
    pub art: Option<DecodedArt>,

    // Per-frame interactive hit widgets
    widgets: Vec<HitItem>,
    lyrics_stage_rect: Option<RectF>,
    pub capsule_rect: RectF,
    pub dirty: bool,
    /// Something outside the open Top Bar popup / calendar changed (clock, stats, widget pills):
    /// the next frame skips repainting the popup when nothing else asked for a frame.
    pub bar_dirty: bool,
    /// Lowest point of everything the last frame drew, shadows included (window DIPs).
    pub content_bottom: f32,
    /// A popup closed on its timer: the main loop re-checks what the (maybe still) cursor is over,
    /// so the pill under it opens.
    pub rehover: bool,
    /// Day of the month the clock last ticked on (the calendar repaints when it changes).
    bar_day: u16,
}

impl UiState {
    pub fn new(config: AppConfig, hardware: HardwareProfile) -> Self {
        let reminders = load_reminders();
        let mut s = Self {
            config,
            hardware,
            display_info: (0, 0, 100),
            kbd_layouts: Vec::new(),
            kbd_current: 0,
            media: MediaInfo::default(),
            lyrics: TrackLyrics::default(),
            volume: VolumeState::default(),
            mic: None,
            audio_devices: Vec::new(),
            audio_inputs: Vec::new(),
            picker_list_rect: None,
            shelf_press: None,
            stats: SystemStats::default(),
            expanded: false,
            settings_open: false,
            audio_picker_open: false,
            media_popup_was_open: false,
            lyric_room: false,
            picker_scroll_y: 0.0,
            picker_max_scroll: 0.0,
            studio_tab: StudioTab::General,
            hovered: false,
            hover_open_at: None,
            collapse_at: None,
            volume_hud_until: None,
            active_notif: None,
            notif_until: None,
            idle_trim_at: None,
            on_screen: true,
            shown_again: false,
            cur_w: 170.0,
            cur_h: 38.0,
            cur_r: 19.0,
            cur_x: (CANVAS_W - 170.0) * 0.5,
            eq_phase: 0.0,
            wavy_phase: 0.0,
            spectrum_bands: [0.0; 5],
            spectrum_beat: 0.0,
            viz_smooth: [0.28; 4],
            viz_live_seen: 0.0,
            ctrl_passthrough: false,
            bar_mode: false,
            bar_rect: None,
            bar_edges: None,
            notif_chip: None,
            notif_icon: None,
            notif_chip_t: 0.0,
            notif_chip_hover: false,
            notif_chip_rect: None,
            notif_home: None,
            notif_paused: None,
            bar_sys_rect: None,
            bar_sys_rects: [None; 3],
            notif_last_area: None,
            notif_tail: 0,
            notif_chip_w: (u64::MAX, 0.0),
            bar_island_room: CANVAS_W - 24.0,
            island_out: false,
            bar_island_cx: CANVAS_W * 0.5,
            bar_block_cur: [None; 3],
            bar_middle: None,
            bar_block_at: None,
            draw_again: false,
            bar_fixed: (0, BarFixedW::default()),
            bar_blocks_sig: [0; 3],
            panel_req: [None; 3],
            panel_asked: [false; 3],
            bar_group_area: [None; 3],
            bar_repaint: RepaintArea::default(),
            title_marquee_t0: Instant::now(),
            bar_date_rect: None,
            cal_hover: false,
            cal_open: false,
            cal_open_at: None,
            cal_close_at: None,
            cal_t: 0.0,
            cal_view: None,
            cal_rect: None,
            cal_last_area: None,
            cal_tail: 0,
            system_hud: None,
            expanded_panel: ExpandedPanel::Media,
            focus_total_secs: 25 * 60,
            focus_rem_secs: 25 * 60,
            focus_running: false,
            focus_last_tick: Instant::now(),
            idle_measured_w: 170.0,
            idle_width_sig: 0,
            idle_metrics: IdleTextMetrics::default(),
            display_pos_secs: 0.0,
            last_pos_tick: Instant::now(),
            smtc_anchor: None,
            seek_hold_until: None,
            lyric_line_idx: None,
            lyric_cur_text: String::new(),
            lyric_prev_text: String::new(),
            lyric_is_real: false,
            lyric_anim: 1.0,
            lyric_line_started_at: Instant::now(),
            lyric_cur_w: 0.0,
            lyric_prev_w: 0.0,
            lyric_prev_scroll_px: 0.0,
            lyric_overflow_px: 0.0,
            lyric_scroll_px: 0.0,
            lyric_pill_measured_w: 280.0,
            lyric_pill_w_sig: 0,
            lyric_prev_sublines: 1,
            lyric_active_sublines: 1,
            lyric_next_sublines: 1,
            lyric_cache_prev2: WrappedBlock::default(),
            lyric_cache_prev: WrappedBlock::default(),
            lyric_cache_cur: WrappedBlock::default(),
            lyric_cache_next: WrappedBlock::default(),
            lyric_cache_prev_anim: WrappedBlock::default(),
            lyric_fixed_col_w: 0.0,
            lyric_fixed_h: 0.0,
            lyric_fixed_song_key: String::new(),
            title_marquee_secs: 0.0,
            title_has_overflow: false,
            media_icon_for: (String::new(), 0),
            media_icon_png: None,
            media_icon: None,
            np_badge_w_sig: 0,
            np_badge_w: 0.0,
            np_title_w_sig: 0,
            np_title_w: 0.0,
            np_artist_w_sig: 0,
            np_artist_w: 0.0,
            fb_lyr_w_sig: 0,
            fb_lyr_w: 0.0,
            exp_lyr_sig: 0,
            exp_lyr_prev2: WrappedBlock::default(),
            exp_lyr_prev: WrappedBlock::default(),
            exp_lyr_cur: WrappedBlock::default(),
            exp_lyr_next: WrappedBlock::default(),
            exp_lyr_intro: WrappedBlock::default(),
            mouse_x: -100.0,
            mouse_y: -100.0,
            wheel_acc: 0,
            wheel_last: None,
            wheel_flipped: false,
            wheel_vol_acc: 0,
            bar_data: crate::widgets::WidgetData::default(),
            bar_pills: [None; 8],
            update: Default::default(),
            update_later: None,
            bar_tray_rect: None,
            active_win: None,
            active_icon: None,
            bar_island_left: None,
            tray_items: Vec::new(),
            tray_art: std::collections::HashMap::new(),
            tray_last_click: None,
            tray_press: None,
            bar_pop: None,
            pop_open: false,
            pop_pending: None,
            pop_close_at: None,
            pop_aim: None,
            cal_aim: None,
            cal_aim_close: false,
            cal_aiming: false,
            tray_menu_at: None,
            bt_pending: None,
            hover_zones: Vec::new(),
            pop_t: 0.0,
            pop_rect: None,
            pop_tail: 0,
            pop_last_area: None,
            pop_want: 0,
            pop_end_confirm: None,
            bin_empty_confirm: None,
            media_hide_confirm: None,
            power_confirm: None,
            hist_cpu: Vec::new(),
            hist_ram: Vec::new(),
            hist_gpu: Vec::new(),
            hist_disk: Vec::new(),
            hist_net: Vec::new(),
            sysmon_rows: Vec::new(),
            pop_apps_rect: None,
            sysmon_show_hidden: false,
            app_icons: std::collections::HashMap::new(),
            wifi_pw_for: None,
            wifi_pw: String::new(),
            wifi_pw_focused: false,
            wifi_pw_show: false,
            wifi_menu: None,
            pop_max_h: 380.0,
            rem_next_at: reminders.iter().any(|r| !r.fired).then(Instant::now),
            reminders,
            rem_input: String::new(),
            rem_focused: false,
            cal_sel: None,
            rem_scroll: 0.0,
            rem_scroll_to: 0.0,
            rem_scroll_max: 0.0,
            rem_show_day: true,
            rem_panel: None,
            active_slider: None,
            order_drag: None,
            order_moved: false,
            order_zones: [RectF::default(); 3],
            order_anim: [None; BAR_PILLS.len()],
            order_anim_at: None,
            look_undo: None,
            look_note: None,
            focused_field: None,
            edit: TextEdit::default(),
            edit_was: String::new(),
            edit_stops: Vec::new(),
            edit_at: Instant::now(),
            edit_drag: false,
            picked: (FieldId::TextColor, [0.0; 3]),
            shades_open: None,
            shades_rect: RectF::default(),
            reveal: false,
            fonts: None,
            scroll_y: 0.0,
            max_scroll: 0.0,
            art_id: 0,
            art: None,
            widgets: Vec::with_capacity(64),
            lyrics_stage_rect: None,
            capsule_rect: RectF {
                x: (CANVAS_W - 170.0) * 0.5,
                y: 12.0,
                w: 170.0,
                h: 38.0,
            },
            dirty: true,
            bar_dirty: false,
            content_bottom: CANVAS_H,
            rehover: false,
            bar_day: 0,
        };
        s.cur_x = s.target_x(s.cur_w);
        s.capsule_rect.x = s.cur_x;
        s.capsule_rect.y = CAPSULE_Y;
        s
    }

    /// Where the pointer counts as being over the Island: up to the screen edge, where a cursor
    /// pushed to the top ends up.
    pub fn hover_hit_rect(&self) -> RectF {
        let cap = self.capsule_rect;
        RectF { y: 0.0, h: cap.y + cap.h, ..cap }
    }

    pub fn is_bluetooth_output_active(&self) -> bool {
        self.audio_devices
            .iter()
            .any(|d| d.is_default && d.is_bluetooth)
    }

    pub fn active_song_offset_key(&self) -> Option<String> {
        if let Some(vid) = self
            .media
            .browser_tab_hint
            .as_ref()
            .and_then(|h| h.video_id.as_deref())
            .filter(|v| v.len() == 11)
        {
            return Some(format!("yt:{vid}"));
        }
        let title = self.media.title.trim();
        if title.is_empty() {
            return None;
        }
        Some(format!(
            "{}|{}",
            title.to_lowercase(),
            self.media.artist.trim().to_lowercase()
        ))
    }

    pub fn current_song_offset(&self) -> f32 {
        if self.config.song_lyrics_offsets.is_empty() {
            return 0.0;
        }
        if let Some(vid) = self
            .media
            .browser_tab_hint
            .as_ref()
            .and_then(|h| h.video_id.as_deref())
            .filter(|v| v.len() == 11)
        {
            let mut buf = [0u8; 14];
            buf[..3].copy_from_slice(b"yt:");
            buf[3..14].copy_from_slice(vid.as_bytes());
            if let Ok(key) = std::str::from_utf8(&buf) {
                return self
                    .config
                    .song_lyrics_offsets
                    .get(key)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(-60.0, 60.0);
            }
        }
        let title = self.media.title.trim();
        if title.is_empty() {
            return 0.0;
        }
        let artist = self.media.artist.trim();
        if title.is_ascii() && artist.is_ascii() && title.len() + 1 + artist.len() <= 256 {
            let mut buf = [0u8; 256];
            let mut n = 0usize;
            for &b in title.as_bytes() {
                buf[n] = b.to_ascii_lowercase();
                n += 1;
            }
            buf[n] = b'|';
            n += 1;
            for &b in artist.as_bytes() {
                buf[n] = b.to_ascii_lowercase();
                n += 1;
            }
            if let Ok(key) = std::str::from_utf8(&buf[..n]) {
                return self
                    .config
                    .song_lyrics_offsets
                    .get(key)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(-60.0, 60.0);
            }
        }
        self.active_song_offset_key()
            .and_then(|k| self.config.song_lyrics_offsets.get(&k).copied())
            .unwrap_or(0.0)
            .clamp(-60.0, 60.0)
    }

    pub fn effective_lyrics_offset(&self) -> f64 {
        let base = if self.config.auto_bt_lyrics_offset && self.is_bluetooth_output_active() {
            self.config.lyrics_bt_offset_secs as f64
        } else {
            self.config.lyrics_offset_secs as f64
        };
        base + self.current_song_offset() as f64
    }

    pub fn show_system_hud(&self) -> bool {
        !self.expanded
            && !self.show_vol_hud()
            && self
                .system_hud
                .as_ref()
                .map(|(_, until)| Instant::now() < *until)
                .unwrap_or(false)
    }

    pub fn on_system_hud(&mut self, kind: SystemHudKind) {
        if !self.config.show_system_huds && !matches!(kind, SystemHudKind::FocusComplete) {
            return;
        }
        let dur_ms = match kind {
            SystemHudKind::FocusComplete
            | SystemHudKind::DeviceConnected(_)
            | SystemHudKind::DeviceDisconnected(_) => 2400,
            SystemHudKind::CapsLock(_)
            | SystemHudKind::NumLock(_)
            | SystemHudKind::Brightness(_) => 1500,
        };
        self.system_hud = Some((
            kind,
            Instant::now() + std::time::Duration::from_millis(dur_ms),
        ));
        self.dirty = true;
    }

    pub fn on_files_dropped(&mut self, paths: Vec<String>) -> Vec<UiEffect> {
        let mut valid_count = 0usize;
        let mut changed = false;
        for path in paths {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                continue;
            }
            valid_count += 1;
            let exists = self
                .config
                .pinned_files
                .iter()
                .any(|p| p.eq_ignore_ascii_case(trimmed));
            if !exists {
                self.config.pinned_files.insert(0, trimmed.to_string());
                if self.config.pinned_files.len() > 12 {
                    self.config.pinned_files.truncate(12);
                }
                changed = true;
            }
        }
        if valid_count == 0 {
            return Vec::new();
        }
        self.hover_open_at = None;
        self.expanded = true;
        self.settings_open = false;
        self.audio_picker_open = false;
        self.expanded_panel = ExpandedPanel::Shelf;
        // If Explorer drag capture prevented hover tracking (or cursor left on drop), schedule a
        // graceful auto-collapse so the File Shelf NEVER gets permanently stuck expanded!
        if !self.hovered {
            self.collapse_at = Some(Instant::now() + std::time::Duration::from_millis(3500));
        } else {
            self.collapse_at = None;
        }
        self.dirty = true;
        if changed {
            vec![UiEffect::SaveConfig]
        } else {
            Vec::new()
        }
    }

    pub fn wants_live_sys_stats(&self) -> bool {
        self.config.show_sys_stats
    }

    pub fn wants_live_spectrum(&self) -> bool {
        self.on_screen
            && self.media.has_session
            && self.media.is_playing
            && self.config.visualizer_style != "classic"
            && ((self.show_now_playing() && self.expanded_panel == ExpandedPanel::Media)
                || (!self.expanded
                    && !self.show_vol_hud()
                    && !self.show_system_hud()
                    && !self.show_notif_banner()
                    && self.config.show_media_in_idle
                    && !self.is_lyric_pill_active()))
    }

    fn karaoke_progress(&self) -> f32 {
        let Some(idx) = self.lyric_line_idx else {
            return 1.0;
        };
        let Some(cur_line) = self.lyrics.lines.get(idx) else {
            return 1.0;
        };
        let next_time = self
            .lyrics
            .lines
            .iter()
            .skip(idx + 1)
            .find(|l| !l.text.trim().is_empty())
            .map(|l| l.time_secs)
            .unwrap_or(cur_line.time_secs + 4.0);
        let span = (next_time - cur_line.time_secs).clamp(1.0, 12.0);
        let eff_pos = (self.display_pos_secs
            - (crate::lyrics::BASE_LYRIC_DELAY_SECS + self.effective_lyrics_offset()))
        .max(0.0);
        ((eff_pos - cur_line.time_secs) / span).clamp(0.0, 1.0) as f32
    }

    /// Lyric font multiplier: slightly smaller in Top Bar mode so wrapped lyrics fit the bar.
    fn lyric_font_mul(&self) -> f32 {
        if self.bar_mode {
            0.92
        } else {
            1.0
        }
    }

    /// Size of the volume / system HUD's insides: the bar's in the Top Bar.
    fn hud_scale(&self) -> f32 {
        if self.bar_mode { self.bar_size() } else { 1.0 }
    }

    /// Size of the whole Top Bar.
    pub fn bar_size(&self) -> f32 {
        self.config.bar_size.clamp(BAR_SIZE_MIN, BAR_SIZE_MAX)
    }

    /// The bar's size slider is held (the bar is redrawn at each step, its strip reserved again
    /// once it is let go).
    pub fn bar_size_dragging(&self) -> bool {
        self.active_slider.is_some_and(|s| s.0 == SliderId::BarSize)
    }

    /// Size of the collapsed pill. Inside the Top Bar it is that of the pills beside it (the
    /// bar's size): "Island Scale" is for what opens.
    fn pill_scale(&self) -> f32 {
        if self.bar_mode {
            self.bar_size()
        } else {
            self.config.scale.clamp(0.85, 1.25)
        }
    }

    /// What plays is shown in the collapsed pill; the Top Bar says so when nothing does.
    fn shows_media(&self) -> bool {
        self.config.show_media_in_idle && (self.media.has_session || self.bar_mode)
    }

    fn compact_pill_h(&self, scale: f32) -> f32 {
        38.0 * scale
    }

    pub fn on_pill_click(&mut self) {
        if !self.expanded {
            self.volume_hud_until = None;
            self.expanded = true;
            self.dirty = true;
        }
    }

    pub fn show_vol_hud(&self) -> bool {
        !self.expanded
            && self
                .volume_hud_until
                .map(|t| Instant::now() < t)
                .unwrap_or(false)
    }

    pub fn show_notif_banner(&self) -> bool {
        !self.bar_mode
            && !self.expanded
            && !self.show_vol_hud()
            && !self.show_system_hud()
            && self.active_notif.is_some()
            && self
                .notif_until
                .map(|t| Instant::now() < t || self.hovered)
                .unwrap_or(false)
    }

    /// Top Bar: the notification is showing as a chip at the right end of the bar.
    fn notif_chip_visible(&self) -> bool {
        self.bar_mode
            && self.active_notif.is_some()
            && self.notif_paused.is_none()
            && self
                .notif_until
                .map(|t| Instant::now() < t || self.notif_chip_hover)
                .unwrap_or(false)
    }

    /// An open popup or the calendar reaches the notification card's place (its glass would
    /// show the card's text through).
    fn notif_covered(&self) -> bool {
        let Some(c) = self.notif_home.filter(|_| self.bar_mode) else { return false };
        [
            self.pop_rect.filter(|_| self.pop_t > 0.001),
            self.cal_rect.filter(|_| self.cal_t > 0.001),
        ]
        .into_iter()
        .flatten()
        .any(|p| p.x < c.x + c.w && c.x < p.x + p.w && p.y < c.y + c.h && c.y < p.y + p.h)
    }

    fn notif_chip_moving(&self) -> bool {
        let target = if self.notif_chip_visible() { 1.0 } else { 0.0 };
        (self.notif_chip_t - target).abs() > 0.001
    }

    /// Clickable area of the Top Bar notification chip (Island canvas DIPs).
    pub fn notif_chip_hit_rect(&self) -> Option<RectF> {
        if self.notif_chip_t > 0.02 {
            self.notif_chip_rect
        } else {
            None
        }
    }

    pub fn set_notif_chip_hover(&mut self, on: bool) {
        if self.notif_chip_hover == on {
            return;
        }
        self.notif_chip_hover = on;
        if !on && self.active_notif.is_some() {
            // Short grace period after the cursor leaves the chip
            self.notif_until = Some(Instant::now() + std::time::Duration::from_millis(1200));
        }
        self.dirty = true;
    }

    /// Top Bar: how wide the collapsed Island is, at most `max` (what plays needs).
    fn bar_music_w(&self, max: f32) -> f32 {
        if self.is_lyric_pill_active() {
            self.lyric_pill_measured_w.max(150.0 * self.pill_scale()).min(max)
        } else {
            self.idle_measured_w.max(92.0).min(max)
        }
    }

    /// Top Bar: the pills of the left group, the middle and the right group, each left to right.
    /// The one long bubble keeps the Island in the middle.
    fn bar_groups_shown(&self) -> [Vec<usize>; 3] {
        let mut g = self.config.bar_groups();
        if self.config.bar_style == "one" {
            for side in [0, 2] {
                g[side].retain(|&i| i != P_MUSIC);
            }
            g[1] = vec![P_MUSIC];
        }
        g
    }

    /// Top Bar: a pill's rect reaching up to the screen's top edge, so the cursor pushed against
    /// the edge is over it.
    fn bar_reach(&self, r: RectF) -> RectF {
        match self.bar_edges {
            Some(e) if e.y < r.y => RectF { y: e.y, h: r.y + r.h - e.y, ..r },
            _ => r,
        }
    }

    /// Top Bar: the popup of pill `key` (as in `AppConfig::click_pills`) opens when hovered, not
    /// on a click.
    pub fn hover_opens(&self, key: &str) -> bool {
        key != "update" && self.config.hover_to_open && !self.config.click_pills.iter().any(|p| p == key)
    }

    /// Top Bar: cursor is over the RAM / CPU / GPU pills (Island canvas DIPs).
    pub fn bar_sys_hit(&self, x: f32, y: f32) -> bool {
        self.bar_mode && self.bar_pills_hit(BarPop::SysMon, x, y)
    }

    /// Top Bar: cursor is over the pill of popup `k` (each RAM / CPU / GPU pill for the System
    /// Monitor), up to the screen's top edge.
    fn bar_pills_hit(&self, k: BarPop, x: f32, y: f32) -> bool {
        let rects = if k == BarPop::SysMon { &self.bar_sys_rects[..] } else { &self.bar_pills[k.idx()..=k.idx()] };
        rects.iter().flatten().any(|&r| self.bar_reach(r).contains(x, y))
    }

    /// Top Bar: cursor is over the date pill or the open calendar popup (Island canvas DIPs), or
    /// on its way from the pill to the popup (`aim_step`).
    pub fn calendar_hit(&mut self, x: f32, y: f32) -> bool {
        if !self.bar_mode {
            return false;
        }
        let Some(pill) = self.bar_date_rect else {
            return false;
        };
        self.cal_aiming = false;
        let Some(cal) = self.cal_rect.filter(|_| self.cal_t > 0.05) else {
            // Over the pill before the popup is out: the cursor may not move again until it
            // heads for the popup.
            let on = self.bar_reach(pill).contains(x, y);
            self.cal_aim = on.then(|| HoverAim::on_pill(x, y));
            return on;
        };
        // The popup, plus the strip between the pill and the popup.
        let bridge = RectF {
            x: pill.x,
            y: pill.y,
            w: pill.w,
            h: (cal.y - pill.y + 1.0).max(0.0),
        };
        let inside = self.bar_reach(pill).contains(x, y) || cal.contains(x, y) || bridge.contains(x, y);
        let grace = self.aim_grace_ms(x, y);
        let until = aim_step(&mut self.cal_aim, inside, grace, pill.y, cal, x, y);
        if inside {
            if self.cal_aim_close {
                self.cal_aim_close = false;
                self.cal_close_at = None;
            }
            return true;
        }
        self.cal_aiming = until.is_some();
        match until {
            Some(t) if !self.rem_focused => {
                self.cal_close_at = Some(t);
                self.cal_aim_close = true;
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    /// How long a cursor at (x, y) may pause on its way to the open popup.
    fn aim_grace_ms(&self, x: f32, y: f32) -> u64 {
        let on_pill = self.bar_pills.iter().chain([&self.bar_date_rect]).flatten().any(|&r| self.bar_reach(r).contains(x, y));
        if on_pill { AIM_GRACE_PILL_MS } else { AIM_GRACE_MS }
    }

    pub fn set_calendar_hover(&mut self, on: bool) {
        if self.cal_hover == on {
            return;
        }
        self.cal_hover = on;
        let now = Instant::now();
        // Same open / close timing settings as the Island's music popup.
        if on {
            self.cal_close_at = None;
            if !self.cal_open && self.hover_opens("date") {
                let delay = self.config.hover_open_delay_ms as u64;
                if delay == 0 {
                    self.cal_open = true;
                    self.pop_open = false;
                    self.pop_pending = None;
                    self.pop_t = 0.0;
                } else {
                    self.cal_open_at = Some(now + std::time::Duration::from_millis(delay));
                }
            }
        } else {
            self.cal_open_at = None;
            if self.cal_open && !self.rem_focused {
                if self.config.instant_collapse {
                    self.cal_open = false;
                } else {
                    let ms = self.config.auto_collapse_ms as u64;
                    self.cal_close_at = Some(now + std::time::Duration::from_millis(ms));
                }
            }
        }
        self.dirty = true;
    }

    /// Month shown in the calendar popup.
    fn cal_month(&self) -> (i32, u32) {
        self.cal_view.unwrap_or_else(|| {
            let t = local_time_parts();
            (t.0 as i32, t.1 as u32)
        })
    }

    fn cal_shift_month(&mut self, delta: i32) {
        let (y, m) = self.cal_month();
        let idx = y * 12 + (m as i32 - 1) + delta;
        self.cal_view = Some((idx.div_euclid(12), (idx.rem_euclid(12) + 1) as u32));
        self.dirty = true;
    }

    fn cal_target(&self) -> f32 {
        if self.cal_open && self.bar_mode {
            1.0
        } else {
            0.0
        }
    }

    /// Notification hold while the user reads it (the chip in Top Bar mode, the Island otherwise)
    /// or while a popup has its place.
    fn notif_held(&self) -> bool {
        if self.bar_mode {
            self.notif_chip_hover || self.notif_paused.is_some()
        } else {
            self.hovered
        }
    }

    pub fn on_notification(&mut self, banner: NotifBanner) {
        if !self.config.show_notifications {
            return;
        }
        let dur = std::time::Duration::from_millis(self.config.notif_duration_ms.clamp(2000, 15000) as u64);
        self.active_notif = Some(banner);
        self.notif_until = Some(Instant::now() + dur);
        self.notif_paused = self.notif_paused.map(|_| dur);
        self.dirty = true;
    }

    /// Extra media-popup height for the microphone row (0 when there is no microphone).
    fn mic_row_h(&self, scale: f32) -> f32 {
        if self.mic.is_some() {
            MIC_ROW_DIP * scale
        } else {
            0.0
        }
    }

    pub fn show_now_playing(&self) -> bool {
        self.expanded && !self.settings_open
    }

    pub fn show_studio(&self) -> bool {
        self.expanded && self.settings_open
    }

    /// True ONLY when synced lyrics are actually available for the playing track — if no lyrics
    /// are found (e.g. non-music YouTube video, podcast, or 90s preview), automatically hides lyrics
    /// and reverts to the original compact Dynamic Island pill (album art + EQ + clock/widgets)!
    pub fn is_lyric_pill_active(&self) -> bool {
        self.config.show_media_in_idle
            && self.media.is_playing
            && self.has_expanded_lyrics()
    }

    #[inline]
    fn track_key_matches(&self) -> bool {
        let t = self.media.title.trim().as_bytes();
        let a = self.media.artist.trim().as_bytes();
        let tk = self.lyrics.track_key.as_bytes();
        tk.len() == t.len() + 1 + a.len()
            && tk[t.len()] == b'|'
            && &tk[..t.len()] == t
            && &tk[t.len() + 1..] == a
    }

    /// True when the expanded Now Playing card should show the centered 3-line Live Lyrics stage.
    pub fn has_expanded_lyrics(&self) -> bool {
        if !self.config.show_lyrics
            || !self.media.has_session
            || self.media.title.trim().is_empty()
        {
            return false;
        }
        self.lyrics.status == LyricStatus::Ready
            && self.track_key_matches()
            && !self.lyrics.lines.is_empty()
    }

    /// The lyrics of the playing song are still being looked for.
    fn lyrics_pending(&self) -> bool {
        self.config.show_lyrics
            && self.media.has_session
            && !self.media.title.trim().is_empty()
            && match self.lyrics.status {
                LyricStatus::Idle => false,
                LyricStatus::Loading => true,
                // Still those of the song before
                LyricStatus::Ready | LyricStatus::NotFound => !self.track_key_matches(),
            }
    }

    /// Gives the media popup its lyric box, or takes it away. The box moves the buttons below it,
    /// so an open popup keeps what it has while lyrics are looked for, and while the pointer is on
    /// Previous / Play / Next or drags a slider: the next click must land on the same button.
    fn sync_lyric_room(&mut self, media_open: bool) {
        let want = self.has_expanded_lyrics();
        if want == self.lyric_room {
            return;
        }
        let on_button = self.widgets.iter().any(|w| {
            matches!(
                w.action,
                WidgetAction::MediaPrev | WidgetAction::MediaToggle | WidgetAction::MediaNext
            ) && w.rect.contains(self.mouse_x, self.mouse_y)
        });
        let in_use = on_button || self.active_slider.is_some();
        if !(media_open && self.media_popup_was_open && (in_use || self.lyrics_pending())) {
            self.lyric_room = want;
            self.dirty |= media_open;
        }
    }

    pub fn on_lyrics_update(&mut self, lyrics: TrackLyrics) {
        if self.media.duration_secs <= 0.0 {
            if let Some(dur) = lyrics.duration_secs {
                if dur > 0.0 {
                    self.media.duration_secs = dur.round();
                }
            }
        }
        self.lyrics = lyrics;
        self.sync_active_lyric(Instant::now(), 0.0);
        self.dirty = true;
    }

    fn lyric_fallback_text(&self) -> String {
        let title = self.media.title.trim();
        format!("\u{266A}  {title}")
    }

    fn lyric_text_align(&self) -> TextAlign {
        match self.config.lyrics_align.as_str() {
            "left" => TextAlign::Left,
            "right" => TextAlign::Right,
            _ => TextAlign::Center,
        }
    }

    fn sync_active_lyric(&mut self, now: Instant, dt: f32) {
        let want_lyrics =
            self.is_lyric_pill_active() || (self.show_now_playing() && self.lyric_room);
        if !want_lyrics {
            return;
        }
        let offset = self.effective_lyrics_offset();
        let matched = self.lyrics.status == LyricStatus::Ready && self.track_key_matches();
        let (next_idx, next_real_line): (Option<usize>, Option<&str>) = if matched {
            match self.lyrics.line_at(self.display_pos_secs, offset).0 {
                Some((idx, line)) => (Some(idx), Some(line)),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let is_real = next_real_line.is_some();
        let text_changed = if let Some(line) = next_real_line {
            self.lyric_cur_text != line
        } else {
            let title = self.media.title.trim();
            match self.lyric_cur_text.strip_prefix("\u{266A}  ") {
                Some(rest) => rest != title,
                None => true,
            }
        };

        if next_idx != self.lyric_line_idx || text_changed || is_real != self.lyric_is_real {
            let next_text = match next_real_line {
                Some(line) => line.to_string(),
                None => self.lyric_fallback_text(),
            };
            if !self.lyric_cur_text.is_empty() && next_text != self.lyric_cur_text {
                self.lyric_prev_text = std::mem::take(&mut self.lyric_cur_text);
                self.lyric_prev_w = self.lyric_cur_w;
                self.lyric_prev_scroll_px = self.lyric_scroll_px;
            }
            self.lyric_line_idx = next_idx;
            self.lyric_cur_text = next_text;
            self.lyric_is_real = is_real;
            let instant_1line = !self.expanded
                && self.config.lyrics_idle_lines.clamp(1, 3) == 1
                && self.config.lyrics_transition == "none";
            let instant = self.config.reduce_motion || !self.on_screen || instant_1line;
            self.lyric_anim = if instant || self.lyric_prev_text.is_empty() { 1.0 } else { 0.0 };
            self.lyric_line_started_at = now;
            self.lyric_cur_w = 0.0;
            self.lyric_prev_w = 0.0;
            self.lyric_prev_scroll_px = 0.0;
            self.lyric_overflow_px = 0.0;
            self.lyric_scroll_px = 0.0;
            self.dirty = true;
        } else if dt > 0.0 && now.duration_since(self.lyric_line_started_at).as_micros() > 500 {
            if self.lyric_anim < 1.0 {
                if self.config.reduce_motion {
                    self.lyric_anim = 1.0;
                } else {
                    let speed = 3.1 * self.config.lyrics_transition_speed.clamp(0.3, 2.5);
                    self.lyric_anim = (self.lyric_anim + dt * speed).min(1.0);
                }
                self.dirty = true;
            }
            if self.lyric_overflow_px > 0.5
                && now.duration_since(self.lyric_line_started_at).as_secs_f32() > 0.65
                && self.lyric_scroll_px < self.lyric_overflow_px
            {
                let s = self.pill_scale();
                self.lyric_scroll_px =
                    (self.lyric_scroll_px + dt * 32.0 * s).min(self.lyric_overflow_px);
                self.dirty = true;
            }
        }
    }

    pub fn target_size(&self) -> (f32, f32, f32) {
        let scale = self.config.scale.clamp(0.85, 1.25);
        if self.show_studio() {
            // Keep Studio at crisp 1.0x so controls never shrink or clip
            (536.0, 412.0, 26.0)
        } else if self.show_now_playing() {
            // Wide enough for the power buttons
            let w = (504.0 * scale).min(CANVAS_W - 16.0);
            let h = match self.expanded_panel {
                ExpandedPanel::Focus => 186.0 * scale,
                ExpandedPanel::Shelf => {
                    if self.config.pinned_files.is_empty() {
                        164.0 * scale
                    } else {
                        let rows = self.config.pinned_files.len().clamp(1, 5) as f32;
                        (112.0 + rows * 34.0).max(156.0) * scale
                    }
                }
                ExpandedPanel::Media => {
                    let lyrics_extra = if self.lyric_room {
                        92.0 * scale
                    } else {
                        0.0
                    };
                    let base_h = 164.0 * scale + lyrics_extra + self.mic_row_h(scale);
                    let picker_extra = if self.audio_picker_open {
                        let count = self.audio_devices.len().clamp(1, 5) as f32;
                        let inputs = if self.audio_inputs.is_empty() {
                            4.0
                        } else {
                            30.0 + self.audio_inputs.len().min(3) as f32 * 34.0
                        };
                        // Rows end ~14 DIP above the popup's bottom edge.
                        (34.0 - PICKER_PULL_UP) + count * 34.0 + inputs
                    } else {
                        0.0
                    };
                    base_h + picker_extra
                }
            };
            (w, h.min(CANVAS_H - 16.0), 26.0 * scale)
        } else if self.show_vol_hud() || self.show_system_hud() {
            let w = if self.show_vol_hud() { 288.0 } else { 276.0 };
            if self.bar_mode {
                // Top Bar: inside the bar (and its block), at the bar's size.
                let u = self.bar_size();
                let h = self.compact_pill_h(u).round();
                ((w * u).min(self.bar_island_room), h, h * 0.5)
            } else {
                let h = if self.show_vol_hud() { 46.0 } else { 44.0 };
                ((w * scale).min(CANVAS_W - 16.0), (h * scale).min(CANVAS_H - 16.0), h * 0.5 * scale)
            }
        } else if self.show_notif_banner() {
            (
                (376.0 * scale).min(CANVAS_W - 16.0),
                (72.0 * scale).min(CANVAS_H - 16.0),
                24.0 * scale,
            )
        } else if self.is_lyric_pill_active() {
            // Uniform Spotify-style compact column width: normal/long lyric sentences wrap into
            // 1, 2, or 3 balanced sub-lines with generous breathing room between sentences 1 / 2 / 3!
            let scale = self.pill_scale();
            let eff_fscale = self.config.font_scale.clamp(0.85, 1.35) * scale;
            let active_lh = (12.8 * self.lyric_font_mul() * eff_fscale * 1.15).max(14.0 * scale);
            let sub_lh = (11.0 * self.lyric_font_mul() * eff_fscale * 1.15).max(12.5 * scale);
            let sentence_gap = 7.5 * scale;

            let lines = if self.has_expanded_lyrics() && self.lyric_is_real {
                self.config.lyrics_idle_lines.clamp(1, 3)
            } else {
                1
            };
            let (h, r) = if self.has_expanded_lyrics() && self.lyric_is_real {
                // Top Bar, one line: it stays inside the bar (2 lines at most, see `wrap_lyric_two_lines`).
                let in_bar = self.bar_mode && lines == 1;
                if !self.config.lyrics_dynamic_width && self.lyric_fixed_h > 20.0 && !in_bar {
                    let rad = if lines >= 2 { 16.0 * scale } else { 18.0 * scale };
                    (self.lyric_fixed_h.round(), rad)
                } else {
                    let a_n = self.lyric_active_sublines.clamp(1, 4) as f32;
                    let n_n = self.lyric_next_sublines.clamp(1, 4) as f32;
                    let p_n = self.lyric_prev_sublines.clamp(1, 4) as f32;
                    let active_h = (active_lh * a_n).max(16.5 * scale);
                    let next_h = (sub_lh * n_n).max(14.0 * scale);
                    let prev_h = (sub_lh * p_n).max(14.0 * scale);
                    match lines {
                        3 => (
                            (prev_h
                                + sentence_gap
                                + active_h
                                + sentence_gap
                                + next_h
                                + 28.0 * scale)
                                .round(),
                            16.0 * scale,
                        ),
                        2 => (
                            (active_h + sentence_gap + next_h + 26.0 * scale).round(),
                            16.0 * scale,
                        ),
                        _ => {
                            let min_h = self.compact_pill_h(scale);
                            let pad_v = 18.0 * scale;
                            let h = if self.bar_mode && a_n <= 2.0 {
                                // Top Bar: 1-2 lines sit inside the bar, no separate frame.
                                min_h.round()
                            } else {
                                (active_h + pad_v).max(min_h).round()
                            };
                            (h, (h * 0.5).min(20.0 * scale))
                        }
                    }
                }
            } else {
                let h = self.compact_pill_h(scale).round();
                (h, h * 0.5)
            };
            let cap_w = if self.bar_mode {
                self.bar_island_room
            } else {
                (if self.config.lyrics_show_icon {
                    480.0 * scale
                } else {
                    460.0 * scale
                })
                .min(CANVAS_W - 24.0)
            };
            (
                self.lyric_pill_measured_w.max(150.0 * scale).min(cap_w),
                h.min(CANVAS_H - 20.0),
                r,
            )
        } else {
            // idle_measured_w already includes exact `scale`!
            let h = self.compact_pill_h(self.pill_scale()).round();
            let max_w = if self.bar_mode { self.bar_island_room.min(420.0) } else { 420.0 };
            (self.idle_measured_w.max(92.0).min(max_w), h, h * 0.5)
        }
    }

    pub fn target_x(&self, w: f32) -> f32 {
        match self.bar_edges.filter(|_| self.bar_mode) {
            // Out of its place in the bar, kept on the screen.
            Some(e) => (self.bar_island_cx - w * 0.5).clamp(e.x + 8.0, (e.x + e.w - w - 8.0).max(e.x + 8.0)),
            None => (CANVAS_W - w) * 0.5,
        }
    }

    pub fn is_spring_moving(&self) -> bool {
        let (tw, th, tr) = self.target_size();
        let tx = self.target_x(tw);
        (self.cur_w - tw).abs() > 0.35
            || (self.cur_h - th).abs() > 0.35
            || (self.cur_r - tr).abs() > 0.25
            || (self.cur_x - tx).abs() > 0.35
    }

    /// The Top Bar popup / calendar itself is moving or has a blinking caret (the Island's own
    /// animations, the bar's pills and marquee don't touch it).
    fn popup_animating(&self) -> bool {
        (self.cal_t - self.cal_target()).abs() > 0.001
            || (self.cal_tail > 0 && self.cal_rect.is_none())
            || self.pop_animating()
            || self.focused_field.is_some()
            || self.rem_focused
            || self.wifi_pw_focused
    }

    pub fn set_on_screen(&mut self, on: bool) {
        self.on_screen = on;
        self.shown_again = on;
        self.dirty = true;
    }

    /// The Island's width is measured only when it is drawn. Shown again, it and its glass take their
    /// new place at once: gliding there from the old one they would cut the text off.
    fn place_when_shown_again(&mut self) {
        if self.shown_again {
            self.rest_at_target();
            self.capsule_rect = RectF { x: self.cur_x, y: CAPSULE_Y, w: self.cur_w, h: self.cur_h };
        }
    }

    /// The part of its way a glass block slides in `dt` seconds.
    fn block_step(&self, dt: f32) -> f32 {
        if self.shown_again { 1.0 } else { 1.0 - (-dt * BAR_BLOCK_SPRING).exp() }
    }

    fn rest_at_target(&mut self) {
        (self.cur_w, self.cur_h, self.cur_r) = self.target_size();
        self.cur_x = self.target_x(self.cur_w);
    }

    /// Hidden: only what was still moving comes to rest, so it isn't seen moving once shown again.
    fn settling(&self) -> bool {
        let pop_target = if self.pop_open && self.bar_mode { 1.0 } else { 0.0 };
        self.is_spring_moving()
            || (self.cal_t - self.cal_target()).abs() > 0.001
            || (self.pop_t - pop_target).abs() > 0.001
    }

    /// Returns true ONLY when pixels actually change every frame (springs, live EQ, lyric transitions, blinking caret).
    /// Static deadline timers (Volume HUD, notification banner, hover/collapse delay, steady lyric lines, idle trim) do NOT spin the GPU!
    pub fn is_animating(&self) -> bool {
        if !self.on_screen {
            return self.settling();
        }
        let lyric_mode = !self.expanded && self.is_lyric_pill_active();
        let eq_active = self.media.has_session
            && self.media.is_playing
            && ((self.show_now_playing() && self.expanded_panel == ExpandedPanel::Media)
                || (!self.expanded
                    && !self.show_vol_hud()
                    && !self.show_system_hud()
                    && !self.show_notif_banner()
                    && self.config.show_media_in_idle
                    && !lyric_mode));

        let karaoke_active = lyric_mode
            && self.lyric_is_real
            && self.media.is_playing
            && self.config.lyrics_idle_lines.clamp(1, 3) == 1
            && self.config.lyrics_transition == "karaoke";

        let wavy_active = self.show_now_playing()
            && self.expanded_panel == ExpandedPanel::Media
            && self.media.has_session
            && self.media.is_playing
            && self.config.progress_style == "wavy";

        let lyric_animating = (lyric_mode
            && (self.lyric_anim < 0.999
                || (self.lyric_overflow_px > 0.5
                    && self.lyric_scroll_px + 0.25 < self.lyric_overflow_px
                    && Instant::now()
                        .duration_since(self.lyric_line_started_at)
                        .as_secs_f32()
                        >= 0.65)))
            || (self.show_now_playing()
                && self.expanded_panel == ExpandedPanel::Media
                && self.lyric_room
                && self.lyric_anim < 0.999);

        let title_marquee_active = (self.show_now_playing()
            && self.expanded_panel == ExpandedPanel::Media
            && self.title_has_overflow)
            || (lyric_mode && !self.lyric_is_real && self.lyric_overflow_px > 0.5);

        self.is_spring_moving()
            || eq_active
            || karaoke_active
            || wavy_active
            || lyric_animating
            || title_marquee_active
            || self.focused_field.is_some()
            || self.notif_chip_moving()
            || self.bar_repaint.pending()
            || self.idle_title_scrolling()
            || (self.cal_t - self.cal_target()).abs() > 0.001
            || self.rem_scroll != self.rem_scroll_to
            || (self.cal_tail > 0 && self.cal_rect.is_none())
            || (self.notif_tail > 0 && self.notif_chip_rect.is_none())
            || self.pop_animating()
    }

    /// Places the popup blur panel for caller `slot`. It follows the popup while it grows, shrinks
    /// or slides too: without it the text behind shows sharp until the popup stands still.
    fn sync_panel(
        &mut self,
        slot: usize,
        rect: Option<(f32, f32, f32, f32, f32)>,
        opacity: f32,
    ) {
        self.panel_req[slot] = rect.map(|rc| (rc, opacity));
        self.panel_asked[slot] = true;
    }

    /// Applies the frame's blur panels once: the open popup's (bar popup, else calendar) and the
    /// notification card's. Callers that did not ask forget theirs.
    fn apply_panel(&mut self, r: &mut NativeRenderer) {
        let asked = std::mem::take(&mut self.panel_asked);
        for (slot, was_asked) in asked.into_iter().enumerate() {
            if !was_asked {
                self.panel_req[slot] = None;
            }
        }
        let [cal, pop, chip] = self.panel_req;
        r.sync_panel_backdrop([pop.or(cal), chip]);
    }

    /// Top Bar: the collapsed "title · artist" line is scrolling (marquee).
    fn idle_title_scrolling(&self) -> bool {
        self.bar_mode
            && !self.expanded
            && self.media.has_session
            && self.media.is_playing
            && self.idle_metrics.title_overflow
            && !self.is_lyric_pill_active()
    }

    /// Returns the exact microseconds until the earliest one-shot UI deadline expires so the main loop
    /// can sleep completely in kernel (0 GPU frames, 0% CPU) instead of redrawing static frames!
    pub fn next_deadline_us(&self) -> Option<u64> {
        let now = Instant::now();
        let mut soonest: Option<Instant> = None;
        let mut consider = |opt: Option<Instant>| {
            if let Some(t) = opt {
                soonest = Some(match soonest {
                    Some(cur) => cur.min(t),
                    None => t,
                });
            }
        };
        consider(self.hover_open_at);
        consider(self.collapse_at);
        consider(self.volume_hud_until);
        consider(self.system_hud.as_ref().map(|(_, t)| *t));
        if self.focus_running {
            consider(Some(self.focus_last_tick + std::time::Duration::from_secs(1)));
        }
        if !self.notif_held() {
            consider(self.notif_until);
        }
        consider(self.idle_trim_at);
        consider(self.cal_open_at);
        consider(self.cal_close_at);
        consider(self.pop_pending.map(|p| p.1));
        consider(self.pop_close_at);
        consider(self.bin_empty_confirm.map(|at| at + BIN_CONFIRM));
        // Reminders: wake for the next one (at least every 10 minutes, so a changed clock or a
        // resume from sleep is caught too)
        consider(
            self.rem_next_at
                .map(|t| t.min(now + std::time::Duration::from_secs(600))),
        );

        // Schedule exact zero-CPU wakeup for the next synced lyric sentence (or marquee start)!
        if !self.expanded && self.is_lyric_pill_active() {
            if self.lyrics.status == LyricStatus::Ready && self.track_key_matches() {
                let offset = self.effective_lyrics_offset();
                let rate = self.media.effective_rate();
                let elapsed = now.duration_since(self.last_pos_tick).as_secs_f64();
                let est_pos = self.estimate_pos_at(now, elapsed, rate);
                let (cur_at_est, next_t) = self.lyrics.line_at(est_pos, offset);
                let est_idx = cur_at_est.map(|(i, _)| i);
                if est_idx != self.lyric_line_idx {
                    // Line boundary already crossed -> trigger immediate deadline_due wakeup!
                    consider(Some(now));
                } else if let Some(nt) = next_t {
                    let delta = (nt - est_pos) / rate;
                    if delta <= 0.002 {
                        consider(Some(now));
                    } else {
                        consider(Some(
                            now + std::time::Duration::from_micros((delta * 1_000_000.0) as u64),
                        ));
                    }
                }
            }
            if self.lyric_overflow_px > 0.5 && self.lyric_scroll_px < 0.1 {
                consider(Some(
                    self.lyric_line_started_at + std::time::Duration::from_millis(650),
                ));
            }
        }

        soonest.map(|t| {
            if t <= now {
                500
            } else {
                (t.duration_since(now).as_micros() as u64).max(500)
            }
        })
    }

    /// How long to sleep for the next deadline. Hidden, one that only a drawn frame clears must not
    /// wake the window over and over.
    pub fn deadline_sleep_us(&self) -> Option<u64> {
        let least = if self.on_screen { 0 } else { 100_000 };
        self.next_deadline_us().map(|us| us.max(least))
    }

    /// Returns desired frame interval in microseconds for continuous animations only:
    /// - Caps collapsed lyric transitions and Auto springs to 120Hz unless the user explicitly
    ///   selects a higher `target_fps`
    /// - 20Hz/30Hz when ONLY tiny EQ bars are moving, 4Hz for blinking caret (near-0% GPU/CPU!)
    pub fn desired_frame_us(&self, effective_hz: u32) -> u64 {
        let explicit_high_hz = self.config.target_fps > 0;
        let full_us = (1_000_000 / effective_hz.clamp(30, 500) as u64).max(1800);
        let auto_spring_us = if explicit_high_hz {
            full_us
        } else {
            full_us.max(8_333) // Cap Auto springs at 120Hz (half GPU frames on 240Hz panels!)
        };
        let lyric_trans_us = if explicit_high_hz {
            full_us
        } else {
            full_us.max(8_333) // 120Hz exact 1/2 VSync lock on 240Hz monitors -> zero beat judder, half GPU!
        };

        if self.active_slider.is_some() || self.order_drag.is_some() {
            full_us
        } else if !self.expanded
            && self.is_lyric_pill_active()
            && (self.lyric_anim < 0.999 || self.is_spring_moving())
        {
            lyric_trans_us
        } else if self.is_spring_moving() {
            auto_spring_us
        } else if self.notif_chip_moving()
            || (self.cal_t - self.cal_target()).abs() > 0.001
            || self.rem_scroll != self.rem_scroll_to
            || (self.cal_tail > 0 && self.cal_rect.is_none())
            || self.pop_moving()
            || (self.notif_tail > 0 && self.notif_chip_rect.is_none())
            || self.bar_repaint.pending()
        {
            // Top Bar notification chip / calendar popup morphs run at the full spring rate.
            auto_spring_us
        } else if self.idle_title_scrolling() {
            33_333 // 30Hz Top Bar "title · artist" marquee
        } else if self.show_now_playing() && self.lyric_room && self.lyric_anim < 0.999 {
            lyric_trans_us
        } else if self.show_now_playing()
            && self.expanded_panel == ExpandedPanel::Media
            && self.title_has_overflow
        {
            33_333 // 30Hz, as the Top Bar title: over a video, each popup frame costs DWM a lot
        } else if (!self.expanded && self.is_lyric_pill_active() && self.lyric_overflow_px > 0.5)
            || self.wifi_spinning()
        {
            // 41Hz long lyric line and Wi-Fi scan icon: about a pixel per step, and each frame
            // repaints the glass.
            24_242
        } else if self.media.has_session && self.media.is_playing {
            if self.expanded {
                if self.wants_live_spectrum() {
                    33_333 // 30Hz live WASAPI FFT visualizer & wavy progress
                } else {
                    41_666 // 24Hz EQ/wavy when expanded
                }
            } else if (self.is_lyric_pill_active()
                && self.config.lyrics_idle_lines.clamp(1, 3) == 1
                && self.config.lyrics_transition == "karaoke")
                || self.wants_live_spectrum()
            {
                41_666 // 24Hz karaoke sweep or live WASAPI spectrum in collapsed pill
            } else {
                66_666 // 15Hz EQ when collapsed pill
            }
        } else {
            // Caret blink only
            250_000
        }
    }

    /// Advances frame-rate-independent damped springs & timers. Returns any side effects.
    /// Predicts the monotonic smoothed lyric playback position at `now`: advances at
    /// `playback_rate`, smoothly eases toward the SMTC anchor without ever stepping backwards
    /// across a lyric boundary, and snaps cleanly on large seeks (>350ms).
    fn estimate_pos_at(&self, now: Instant, elapsed: f64, rate: f64) -> f64 {
        if !self.media.is_playing {
            return self.display_pos_secs;
        }
        let predicted = self.display_pos_secs + elapsed.max(0.0) * rate;
        let next = if let Some((anchor_pos, anchor_at)) = self.smtc_anchor {
            let target = anchor_pos + now.saturating_duration_since(anchor_at).as_secs_f64() * rate;
            let err = target - predicted;
            if err.abs() > 0.35 {
                target
            } else {
                // Frame-rate-independent exponential convergence toward audio anchor, never backwards!
                let gain = (1.0 - (-6.0 * elapsed.max(0.0)).exp()).clamp(0.0, 1.0);
                (predicted + err * gain).max(self.display_pos_secs)
            }
        } else {
            predicted
        };
        if self.media.duration_secs > 0.0 {
            next.min(self.media.duration_secs).max(0.0)
        } else {
            next.max(0.0)
        }
    }

    pub fn tick(&mut self, dt: f32) -> Vec<UiEffect> {
        let mut effects = Vec::new();
        let now = Instant::now();

        // The audio devices come up with the media popup, or not, as its button was last left.
        let media_open = self.show_now_playing() && self.expanded_panel == ExpandedPanel::Media;
        if media_open && !self.media_popup_was_open {
            self.audio_picker_open = self.config.show_audio_devices;
            self.picker_scroll_y = 0.0;
            effects.push(UiEffect::RefreshAudio);
            self.dirty = true;
        }
        self.sync_lyric_room(media_open);
        self.media_popup_was_open = media_open;

        // Hover-to-open timer
        if let Some(open_at) = self.hover_open_at {
            if now >= open_at {
                self.hover_open_at = None;
                if self.hovered && !self.expanded {
                    self.volume_hud_until = None;
                    self.expanded = true;
                    self.dirty = true;
                }
            }
        }

        // Delayed collapse timer (when instantCollapse is OFF)
        if let Some(col_at) = self.collapse_at {
            if now >= col_at {
                self.collapse_at = None;
                if !self.hovered && !self.settings_open && self.active_slider.is_none() {
                    self.expanded = false;
                    self.audio_picker_open = false;
                    self.idle_trim_at = Some(now + std::time::Duration::from_millis(1200));
                    self.dirty = true;
                }
            }
        }

        // Volume HUD auto-dismiss
        if let Some(until) = self.volume_hud_until {
            if now >= until {
                self.volume_hud_until = None;
                self.dirty = true;
            }
        }

        // System HUD auto-dismiss (Caps/NumLock, Brightness, Bluetooth/USB, Focus complete)
        if let Some((_, until)) = self.system_hud {
            if now >= until {
                self.system_hud = None;
                self.dirty = true;
            }
        }

        // Pomodoro Focus Timer (event-driven 1Hz tick — zero GPU spin when idle!)
        if self.focus_running {
            let elapsed_secs = now.duration_since(self.focus_last_tick).as_secs() as u32;
            if elapsed_secs >= 1 {
                self.focus_last_tick += std::time::Duration::from_secs(elapsed_secs as u64);
                self.focus_rem_secs = self.focus_rem_secs.saturating_sub(elapsed_secs);
                self.dirty = true;
                if self.focus_rem_secs == 0 {
                    self.focus_running = false;
                    self.focus_rem_secs = self.focus_total_secs;
                    self.on_system_hud(SystemHudKind::FocusComplete);
                }
            }
        }

        // The notification card gives way to a popup opening over it, and comes back for the
        // time it had left once the popup is gone.
        let covered = self.active_notif.is_some() && self.notif_covered();
        match (covered, self.notif_paused) {
            (true, None) => {
                self.notif_paused = self.notif_until.map(|t| t.saturating_duration_since(now));
                self.dirty = true;
            }
            (false, Some(left)) => {
                self.notif_paused = None;
                self.notif_until = self
                    .notif_until
                    .map(|_| now + left.max(std::time::Duration::from_millis(1200)));
                self.dirty = true;
            }
            _ => {}
        }

        // Notification banner auto-dismiss (pauses while hovered so user can read/click!)
        if let Some(until) = self.notif_until {
            if !self.notif_held() && now >= until {
                self.notif_until = None;
                self.active_notif = None;
                self.dirty = true;
            }
        }

        // Top Bar notification chip: slide/fade in and out smoothly
        {
            let visible = self.notif_chip_visible();
            if visible {
                let new_id = self.active_notif.as_ref().map(|n| n.id);
                if self.notif_chip.as_ref().map(|n| n.id) != new_id {
                    self.notif_chip = self.active_notif.clone();
                }
            }
            let target = if visible { 1.0 } else { 0.0 };
            if (self.notif_chip_t - target).abs() > 0.001 {
                // Hidden: at once, or it would still be fading when the bar is shown again.
                let k = if self.on_screen { 1.0 - (-dt.clamp(0.0, 0.05) * 11.0).exp() } else { 1.0 };
                self.notif_chip_t += (target - self.notif_chip_t) * k;
                if (self.notif_chip_t - target).abs() <= 0.003 {
                    self.notif_chip_t = target;
                }
                self.dirty = true;
            }
            if self.notif_chip_t <= 0.0 && !visible {
                self.notif_chip = None;
                self.notif_chip_rect = None;
                self.notif_chip_hover = false;
            }
        }

        // Top Bar calendar popup: hover-delayed open, grace-delayed close, smooth morph
        {
            let now_c = Instant::now();
            if self.cal_open_at.is_some_and(|t| now_c >= t) {
                self.cal_open_at = None;
                self.cal_open = true;
                // One popup at a time (they share the blur panel)
                self.pop_open = false;
                self.pop_pending = None;
                self.pop_t = 0.0;
                self.dirty = true;
            }
            if self.cal_close_at.is_some_and(|t| now_c >= t) {
                self.cal_close_at = None;
                self.cal_aim_close = false;
                // Also when an aim ran out with the cursor parked beside the pill: hovering the
                // pill again must count as a new hover.
                self.cal_hover = false;
                self.cal_open = false;
                self.rehover = true;
                self.dirty = true;
            }
            if self.cal_open && self.cal_t <= 0.0 {
                self.drop_old_reminders();
            }
            let target = self.cal_target();
            if (self.cal_t - target).abs() > 0.001 {
                // Same spring as the Island's own popups (music popup morph).
                let speed = 18.0 * self.config.animation_speed.clamp(0.3, 2.0);
                let k = if self.config.reduce_motion {
                    1.0
                } else {
                    1.0 - (-speed * dt.clamp(0.001, 0.05)).exp()
                };
                self.cal_t += (target - self.cal_t) * k;
                if (self.cal_t - target).abs() <= 0.003 {
                    self.cal_t = target;
                }
                self.dirty = true;
            }
            if self.cal_t <= 0.0 && !self.cal_open {
                self.cal_view = None;
                self.cal_sel = None;
                self.rem_show_day = true;
                self.rem_panel = None;
            }
            if self.rem_scroll != self.rem_scroll_to {
                let k = if self.config.reduce_motion {
                    1.0
                } else {
                    1.0 - (-REM_SCROLL_SPEED * dt.clamp(0.001, 0.05)).exp()
                };
                self.rem_scroll += (self.rem_scroll_to - self.rem_scroll) * k;
                if (self.rem_scroll - self.rem_scroll_to).abs() < 0.3 {
                    self.rem_scroll = self.rem_scroll_to;
                }
                self.dirty = true;
            }
        }

        if self.bin_empty_confirm.is_some_and(|at| at.elapsed() >= BIN_CONFIRM) {
            self.bin_empty_confirm = None;
            self.dirty = true;
        }
        if self.rem_next_at.is_some_and(|t| Instant::now() >= t) {
            self.fire_due_reminders();
        }

        if self.power_confirm.is_some_and(|(_, at)| at.elapsed().as_secs_f32() > 3.0 || !self.expanded) {
            self.power_confirm = None;
            self.dirty = true;
        }
        if self.media_hide_confirm.as_ref().is_some_and(|(_, at)| at.elapsed().as_secs_f32() > 3.0) {
            self.media_hide_confirm = None;
            self.dirty = true;
        }

        // Top Bar widget popups: hover-delayed open (Recycle Bin, System Monitor), close, morph
        {
            let now_p = Instant::now();
            if let Some((k, at)) = self.pop_pending {
                if now_p >= at {
                    self.open_bar_pop(k);
                }
            }
            if self.pop_close_at.is_some_and(|t| now_p >= t) {
                self.close_bar_pop();
                self.rehover = true;
            }
            let target = if self.pop_open && self.bar_mode { 1.0 } else { 0.0 };
            if (self.pop_t - target).abs() > 0.001 {
                let speed = 18.0 * self.config.animation_speed.clamp(0.3, 2.0);
                let k = if self.config.reduce_motion {
                    1.0
                } else {
                    1.0 - (-speed * dt.clamp(0.001, 0.05)).exp()
                };
                self.pop_t += (target - self.pop_t) * k;
                if (self.pop_t - target).abs() <= 0.003 {
                    self.pop_t = target;
                }
                self.dirty = true;
            }
            if self.pop_t <= 0.0 && !self.pop_open && self.bar_pop.is_some() {
                self.bar_pop = None;
                self.sysmon_rows.clear();
                self.sysmon_show_hidden = false;
                self.app_icons.clear();
                self.wifi_menu = None;
                self.wifi_pw_for = None;
                self.wifi_pw.clear();
                self.wifi_pw_show = false;
                if self.wifi_pw_focused {
                    self.wifi_pw_focused = false;
                    effects.push(UiEffect::SetFocusable(false));
                }
            }
            let want = match self.bar_pop.filter(|_| self.pop_open) {
                Some(BarPop::Wifi) => crate::widgets::WANT_WIFI,
                Some(BarPop::Bluetooth) => crate::widgets::WANT_BT,
                Some(BarPop::SysMon) => crate::widgets::WANT_SYSMON,
                Some(BarPop::Kbd) => crate::widgets::WANT_KBD,
                _ => crate::widgets::WANT_NONE,
            };
            if want != self.pop_want {
                if want == crate::widgets::WANT_SYSMON {
                    self.hist_gpu.clear();
                    self.hist_disk.clear();
                    self.hist_net.clear();
                }
                self.pop_want = want;
                effects.push(UiEffect::WidgetWant(want));
            }
        }

        // Idle RAM & GPU working-set trim (runs in both ultra-low and balanced modes!)
        if let Some(trim_at) = self.idle_trim_at {
            if now >= trim_at {
                self.idle_trim_at = None;
                if !self.expanded && self.config.memory_mode != "performance" {
                    effects.push(UiEffect::TrimRam);
                }
            }
        }

        // Smooth sub-10ms monotonic playback clock (rate-aware + anchor-convergent, zero backward snap!)
        if self.media.is_playing
            && self.active_slider.map(|s| s.0) != Some(SliderId::Seek)
            && self.seek_hold_until.map(|t| now > t).unwrap_or(true)
        {
            let elapsed = now.duration_since(self.last_pos_tick).as_secs_f64();
            if elapsed > 0.0 {
                let rate = self.media.effective_rate();
                self.display_pos_secs = self.estimate_pos_at(now, elapsed, rate);
                self.last_pos_tick = now;
            }
        } else {
            self.last_pos_tick = now;
            // Clear stale anchor while paused or seeking so resuming NEVER adds paused wall time!
            self.smtc_anchor = None;
        }

        self.sync_active_lyric(now, dt);

        // Ping-pong marquee clock for long song titles/artists (Now Playing or fallback lyric pill)
        if self.show_now_playing() || (self.is_lyric_pill_active() && !self.lyric_is_real) {
            self.title_marquee_secs = (self.title_marquee_secs + dt) % 3600.0;
        } else {
            self.title_marquee_secs = 0.0;
        }

        // Equalizer, smoothed visualizer & wavy progress bar phases
        if self.media.has_session && self.media.is_playing {
            self.eq_phase = (self.eq_phase + dt * 6.5) % (std::f32::consts::TAU * 100.0);
            self.wavy_phase = (self.wavy_phase + dt * 5.2) % (std::f32::consts::TAU * 100.0);
        }
        // Frame-rate-independent 4-bar visualizer smoothing (zero 4<->5 bar geometry flicker!)
        let has_signal = self.spectrum_bands.iter().any(|&v| v > 0.01);
        if has_signal && self.media.is_playing && self.config.visualizer_style != "classic" {
            self.viz_live_seen = (self.viz_live_seen + dt * 4.0).min(1.0);
        } else {
            self.viz_live_seen = (self.viz_live_seen - dt * 0.8).max(0.0);
        }
        let freqs = [1.0f32, 1.35, 0.85, 1.18];
        let offsets = [0.0f32, 1.2, 2.4, 0.6];
        let live_targets = [
            self.spectrum_bands[0],
            (self.spectrum_bands[1] * 0.65 + self.spectrum_bands[2] * 0.35),
            (self.spectrum_bands[2] * 0.45 + self.spectrum_bands[3] * 0.55),
            (self.spectrum_bands[3] * 0.35 + self.spectrum_bands[4] * 0.65),
        ];
        let alpha = (1.0 - (-14.0 * dt.clamp(0.001, 0.05)).exp()).clamp(0.05, 1.0);
        for i in 0..4 {
            let target = if !self.media.is_playing {
                0.30
            } else if self.config.visualizer_style == "classic" || self.viz_live_seen <= 0.01 {
                0.30 + 0.70 * ((self.eq_phase * freqs[i] + offsets[i]).sin() * 0.5 + 0.5)
            } else {
                // Blend smoothly between live FFT energy and classic sine during transitions
                let sine_lvl =
                    0.30 + 0.70 * ((self.eq_phase * freqs[i] + offsets[i]).sin() * 0.5 + 0.5);
                let live_lvl = (0.28 + live_targets[i].clamp(0.0, 1.0) * 0.72).clamp(0.28, 1.0);
                sine_lvl + (live_lvl - sine_lvl) * self.viz_live_seen
            };
            self.viz_smooth[i] += (target - self.viz_smooth[i]) * alpha;
        }

        // Critically-damped exponential spring interpolation (identically silky at 60Hz..360Hz!)
        let (tw, th, tr) = self.target_size();
        let tx = self.target_x(tw);
        if self.config.reduce_motion {
            self.rest_at_target();
        } else {
            let speed = 18.0 * self.config.animation_speed.clamp(0.3, 2.0);
            let alpha = 1.0 - (-speed * dt.clamp(0.001, 0.05)).exp();
            self.cur_w += (tw - self.cur_w) * alpha;
            self.cur_h += (th - self.cur_h) * alpha;
            self.cur_r += (tr - self.cur_r) * alpha;
            self.cur_x += (tx - self.cur_x) * alpha;
            if (self.cur_w - tw).abs() < 0.35 {
                self.cur_w = tw;
            }
            if (self.cur_h - th).abs() < 0.35 {
                self.cur_h = th;
            }
            if (self.cur_r - tr).abs() < 0.25 {
                self.cur_r = tr;
            }
            if (self.cur_x - tx).abs() < 0.35 {
                self.cur_x = tx;
            }
        }

        self.capsule_rect = RectF {
            x: self.cur_x,
            y: CAPSULE_Y,
            w: self.cur_w,
            h: self.cur_h,
        };
        effects
    }

    pub fn on_hover_enter(&mut self) {
        self.hovered = true;
        self.collapse_at = None;
        self.idle_trim_at = None;
        // When a notification banner is showing, hovering keeps it open for reading/clicking
        // instead of immediately replacing it with the media player!
        if self.show_notif_banner() {
            self.dirty = true;
            return;
        }
        if !self.expanded && self.config.hover_to_open {
            let delay_ms = self.config.hover_open_delay_ms as u64;
            if delay_ms == 0 {
                self.volume_hud_until = None;
                self.expanded = true;
            } else {
                self.hover_open_at =
                    Some(Instant::now() + std::time::Duration::from_millis(delay_ms));
            }
        }
        self.dirty = true;
    }

    pub fn on_hover_leave(&mut self) {
        self.hovered = false;
        self.hover_open_at = None;

        // While Settings Studio is open, NEVER auto-collapse on cursor leave!
        if self.settings_open || self.active_slider.is_some() {
            return;
        }

        if self.active_notif.is_some() && !self.expanded && !self.bar_mode {
            // Give a short grace period after cursor leaves notification banner
            self.notif_until = Some(Instant::now() + std::time::Duration::from_millis(1200));
            self.dirty = true;
        }

        if self.expanded {
            if self.config.instant_collapse {
                // Instant 0ms collapse the exact moment cursor exits Dynamic Island border!
                self.expanded = false;
                self.audio_picker_open = false;
                self.idle_trim_at = Some(Instant::now() + std::time::Duration::from_millis(1200));
            } else if self.config.auto_collapse_ms > 0 {
                self.collapse_at = Some(
                    Instant::now()
                        + std::time::Duration::from_millis(self.config.auto_collapse_ms as u64),
                );
            }
            self.dirty = true;
        }
    }

    pub fn on_volume_external(&mut self, vol: VolumeState) {
        self.volume = vol;
        if self.config.show_volume_hud && !self.expanded {
            self.volume_hud_until = Some(Instant::now() + std::time::Duration::from_millis(1600));
        }
        self.dirty = true;
    }

    /// The answer to `UiEffect::RefreshAudio`.
    pub fn on_audio_read(&mut self, read: AudioRead) {
        if self.audio_devices != read.outputs
            || self.audio_inputs != read.inputs
            || self.mic != read.mic
        {
            self.audio_devices = read.outputs;
            self.audio_inputs = read.inputs;
            self.mic = read.mic;
            self.dirty = true;
        }
    }

    pub fn on_media_update(&mut self, mut media: MediaInfo) {
        // The message pump drains every pending update before the next frame decodes the art,
        // so a quick follow-up update (same artwork id, bytes already handed over) must not
        // drop the cover that is still waiting to be decoded: it would never be sent again.
        if media.thumbnail_bytes.is_none()
            && media.thumbnail_id != 0
            && media.thumbnail_id == self.media.thumbnail_id
            && media.thumbnail_id != self.art_id
        {
            media.thumbnail_bytes = self.media.thumbnail_bytes.take();
        }
        let track_changed =
            media.title.trim() != self.media.title.trim()
                || media.artist.trim() != self.media.artist.trim();
        let seek_locked = self
            .seek_hold_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let now = Instant::now();
        if self.active_slider.map(|s| s.0) != Some(SliderId::Seek)
            && !seek_locked
            && (track_changed || media.has_valid_position)
        {
            if track_changed && !media.has_valid_position {
                self.display_pos_secs = 0.0;
                self.smtc_anchor = None;
                self.last_pos_tick = now;
            } else {
                let rate = media.effective_rate();
                let hop = if media.is_playing {
                    media
                        .position_updated_at
                        .map(|t| now.saturating_duration_since(t).as_secs_f64())
                        .unwrap_or(0.0)
                        .min(1.0)
                        * rate
                } else {
                    0.0
                };
                let pos = if media.duration_secs > 0.0 {
                    (media.position_secs + hop).min(media.duration_secs)
                } else {
                    media.position_secs + hop
                };
                // Only keep a live convergence anchor when actively playing with a valid SMTC timeline!
                self.smtc_anchor = if media.is_playing && media.has_valid_position {
                    Some((pos, now))
                } else {
                    None
                };
                // Snap immediately on track change, pause/resume, or real seek (>350ms drift).
                // Smaller SMTC jitter converges smoothly via `estimate_pos_at` without ever stepping backwards!
                let diff = pos - self.display_pos_secs;
                let snap = track_changed
                    || !media.is_playing
                    || !self.media.is_playing
                    || diff.abs() > 0.35;
                if snap {
                    self.display_pos_secs = pos;
                    self.last_pos_tick = now;
                }
            }
        } else if !media.is_playing {
            self.smtc_anchor = None;
        }
        if track_changed {
            self.art = None;
            self.art_id = 0;
            self.lyric_line_idx = None;
            self.lyric_cur_text.clear();
            self.lyric_prev_text.clear();
            self.title_marquee_secs = 0.0;
            self.title_has_overflow = false;
            self.lyric_is_real = false;
            self.lyric_anim = 1.0;
            self.lyric_cur_w = 0.0;
            self.lyric_prev_w = 0.0;
            self.lyric_prev_scroll_px = 0.0;
            self.lyric_overflow_px = 0.0;
            self.lyric_scroll_px = 0.0;
        }
        self.media = media;
        self.sync_active_lyric(now, 0.0);
        self.dirty = true;
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> Vec<UiEffect> {
        let prev_hov = if self.expanded && self.active_slider.is_none() {
            self.widgets
                .iter()
                .rposition(|w| w.rect.contains(self.mouse_x, self.mouse_y))
        } else {
            None
        };
        let prev_lyr_hov = self
            .lyrics_stage_rect
            .map(|r| r.contains(self.mouse_x, self.mouse_y))
            .unwrap_or(false);
        let (ox, oy) = (self.mouse_x, self.mouse_y);
        self.mouse_x = x;
        self.mouse_y = y;
        // Arrived in a popup it was heading for: the close an unfinished aim set is off (the
        // hover check may not have run yet).
        if self.pop_t > 0.01 && self.pop_rect.is_some_and(|r| r.contains(x, y)) {
            self.pop_close_at = None;
        }
        if self.cal_aim_close && self.cal_t > 0.01 && self.cal_rect.is_some_and(|r| r.contains(x, y)) {
            self.cal_aim_close = false;
            self.cal_close_at = None;
        }
        let mut effects = Vec::new();
        if let Some((idx, px, py)) = self.shelf_press {
            if (x - px).abs() + (y - py).abs() > 6.0 {
                self.shelf_press = None;
                if let Some(p) = self.config.pinned_files.get(idx).cloned() {
                    effects.push(UiEffect::StartFileDragOut(p));
                }
            }
            return effects;
        }
        if self.edit_drag {
            self.edit.go_to_char(self.edit_char_at(x), true);
            self.dirty = true;
        } else if self.order_drag.is_some() {
            self.drag_bar_pill(x, y);
        } else if let Some((sid, rect, min, max)) = self.active_slider {
            self.apply_slider_pos(sid, rect, min, max, x, &mut effects, false);
            self.dirty = true;
        } else if (self.cal_t > 0.01
            && self.cal_rect.is_some_and(|r| r.contains(x, y) || r.contains(ox, oy)))
            || (self.pop_t > 0.01 && self.pop_rect.is_some_and(|r| r.contains(x, y) || r.contains(ox, oy)))
        {
            // Calendar / widget popup: hover highlights on days, rows and buttons. Redraw only
            // when the cursor enters or leaves one (every move redrew the whole glass panel).
            let flips = |r: &RectF| r.contains(ox, oy) != r.contains(x, y);
            if self.widgets.iter().any(|w| flips(&w.rect)) || self.hover_zones.iter().any(flips) {
                self.dirty = true;
            }
        } else if self.expanded {
            let next_hov = self
                .widgets
                .iter()
                .rposition(|w| w.rect.contains(x, y));
            let next_lyr_hov = self
                .lyrics_stage_rect
                .map(|r| r.contains(x, y))
                .unwrap_or(false);
            if next_hov != prev_hov || next_lyr_hov != prev_lyr_hov {
                self.dirty = true;
            }
        }
        effects
    }

    /// Returns `(effects, can_start_drag)`.
    pub fn on_mouse_down(&mut self, x: f32, y: f32) -> (Vec<UiEffect>, bool) {
        self.mouse_x = x;
        self.mouse_y = y;
        self.look_note = None;
        let mut effects = Vec::new();

        // Commit any open text field if clicking outside it
        let clicked_widget = self
            .widgets
            .iter()
            .rev()
            .find(|w| w.rect.contains(x, y))
            .map(|w| (w.rect, w.action.clone()));

        if self.rem_focused
            && !matches!(
                clicked_widget,
                Some((_, WidgetAction::RemFocus | WidgetAction::RemAdd))
            )
        {
            self.rem_unfocus(&mut effects);
        }
        if self.wifi_pw_focused
            && !matches!(
                clicked_widget,
                Some((_, WidgetAction::WifiPwFocus | WidgetAction::WifiPwShow | WidgetAction::WifiPwConnect))
            )
        {
            self.wifi_pw_unfocus(&mut effects);
        }
        let menu_ssid = self.wifi_menu.take().map(|m| m.0);
        if menu_ssid.is_some() {
            self.dirty = true;
        }
        if let Some(prev_field) = self.focused_field {
            let same_field = matches!(
                clicked_widget,
                Some((_, WidgetAction::FocusField(f))) if f == prev_field
            );
            if !same_field {
                self.commit_focused_field(&mut effects);
                effects.push(UiEffect::SetFocusable(false));
            }
        }

        if let Some((rect, action)) = clicked_widget {
            match action {
                WidgetAction::OpenTaskManager => {
                    effects.push(UiEffect::OpenFilePath("taskmgr.exe".to_string()))
                }
                WidgetAction::CalPrevMonth => self.cal_shift_month(-1),
                WidgetAction::CalNextMonth => self.cal_shift_month(1),
                WidgetAction::CalThisMonth => self.cal_view = None,
                WidgetAction::CalPickDay(y, m, d) => {
                    let t = local_time_parts();
                    let today = (t.0 as i32, t.1 as u32, t.2 as u32);
                    self.cal_sel = if (y, m, d) == today { None } else { Some((y, m, d)) };
                    self.rem_show_day = true;
                }
                WidgetAction::RemFocus => {
                    if !self.rem_focused {
                        self.rem_focused = true;
                        effects.push(UiEffect::SetFocusable(true));
                    }
                }
                WidgetAction::RemAdd => self.rem_add(),
                WidgetAction::RemDelete(id) => {
                    self.reminders.retain(|r| r.id != id);
                    self.save_reminders();
                }
                WidgetAction::BarPopToggle(k) => {
                    let click_closes = !self.hover_opens(k.key());
                    if click_closes && self.pop_open && self.bar_pop == Some(k) {
                        self.close_bar_pop();
                    } else {
                        self.open_bar_pop(k);
                    }
                }
                WidgetAction::CalToggle => {
                    let open = !self.cal_open;
                    if open {
                        self.close_bar_pop();
                        self.pop_pending = None;
                        self.pop_t = 0.0;
                        self.cal_close_at = None;
                    }
                    self.cal_open = open;
                }
                WidgetAction::TrayIcon(key) => {
                    self.tray_press = Some((key, false));
                }
                WidgetAction::HideApp(i) => {
                    if i < self.sysmon_rows.len() {
                        let a = self.sysmon_rows.remove(i);
                        if !self.config.sysmon_hidden.iter().any(|h| h.eq_ignore_ascii_case(&a.name)) {
                            self.config.sysmon_hidden.push(a.name);
                            effects.push(UiEffect::SaveConfig);
                        }
                        // Keep the other rows where they are; fill the freed slot at the end.
                        let hidden = &self.config.sysmon_hidden;
                        let extra = self.bar_data.sysmon.apps.iter().find(|f| {
                            !hidden.iter().any(|h| h.eq_ignore_ascii_case(&f.name))
                                && !self.sysmon_rows.iter().any(|r| r.name == f.name)
                        });
                        if let Some(f) = extra {
                            self.sysmon_rows.push(f.clone());
                        }
                    }
                }
                WidgetAction::UnhideApp(i) => {
                    if i < self.config.sysmon_hidden.len() {
                        self.config.sysmon_hidden.remove(i);
                        effects.push(UiEffect::SaveConfig);
                        if self.config.sysmon_hidden.is_empty() {
                            self.sysmon_show_hidden = false;
                        }
                        let fresh = self.bar_data.sysmon.apps.clone();
                        self.sysmon_rows.clear();
                        self.update_sysmon_rows(&fresh);
                    }
                }
                WidgetAction::ToggleShowHidden => self.sysmon_show_hidden = !self.sysmon_show_hidden,
                WidgetAction::WifiRow(i) => {
                    if let Some(n) = self.bar_data.wifi_nets.get(i).cloned() {
                        if n.connected {
                            // already joined
                        } else if !n.profile.is_empty() || (!n.secured && n.joinable()) {
                            effects.push(UiEffect::WifiCmd(crate::widgets::WifiCmd::Connect {
                                ssid: n.ssid.clone(),
                                profile: n.profile.clone(),
                                password: None,
                                auth: n.auth,
                                cipher: n.cipher,
                            }));
                            self.bar_data.wifi_connecting = Some(n.ssid);
                            self.bar_data.wifi_failed = None;
                            self.wifi_pw_for = None;
                        } else if n.joinable() {
                            if self.wifi_pw_for.as_deref() != Some(n.ssid.as_str()) {
                                self.wifi_pw.clear();
                                self.wifi_pw_show = false;
                            }
                            self.wifi_pw_for = Some(n.ssid);
                            if !self.wifi_pw_focused {
                                self.wifi_pw_focused = true;
                                effects.push(UiEffect::SetFocusable(true));
                            }
                        } else {
                            // Enterprise / WEP networks: Windows' own sign-in
                            effects.push(UiEffect::OpenSettings("ms-availablenetworks:"));
                        }
                    }
                }
                WidgetAction::WifiPwFocus => {
                    if !self.wifi_pw_focused {
                        self.wifi_pw_focused = true;
                        effects.push(UiEffect::SetFocusable(true));
                    }
                }
                WidgetAction::WifiPwShow => self.wifi_pw_show = !self.wifi_pw_show,
                WidgetAction::WifiPwConnect => self.wifi_pw_connect(&mut effects),
                WidgetAction::OpenWifiSettings => effects.push(UiEffect::OpenSettings("ms-settings:network-wifi")),
                WidgetAction::WifiMenu(item) => {
                    let net = menu_ssid
                        .as_ref()
                        .and_then(|ssid| self.bar_data.wifi_nets.iter().find(|n| &n.ssid == ssid))
                        .cloned();
                    if let Some(n) = net {
                        use crate::widgets::WifiCmd;
                        match item {
                            WIFI_MENU_CONNECT => {
                                effects.push(UiEffect::WifiCmd(WifiCmd::Connect {
                                    ssid: n.ssid.clone(),
                                    profile: n.profile.clone(),
                                    password: None,
                                    auth: n.auth,
                                    cipher: n.cipher,
                                }));
                                self.bar_data.wifi_connecting = Some(n.ssid);
                            }
                            WIFI_MENU_DISCONNECT => effects.push(UiEffect::WifiCmd(WifiCmd::Disconnect)),
                            WIFI_MENU_PROPERTIES => effects.push(UiEffect::OpenSettings("ms-settings:network-wifi")),
                            WIFI_MENU_FORGET => effects.push(UiEffect::WifiCmd(WifiCmd::Forget(n.profile))),
                            WIFI_MENU_AUTO => {
                                let on = !n.auto_connect.unwrap_or(false);
                                if let Some(m) = self.bar_data.wifi_nets.iter_mut().find(|m| m.ssid == n.ssid) {
                                    m.auto_connect = Some(on);
                                }
                                effects.push(UiEffect::WifiCmd(WifiCmd::SetAutoConnect(n.profile, on)));
                            }
                            _ => {}
                        }
                    }
                }
                WidgetAction::Update(act) => self.update_click(act, &mut effects),
                WidgetAction::OpenRecycleBin => effects.push(UiEffect::OpenRecycleBin),
                WidgetAction::EmptyRecycleBin => {
                    let armed = self.bin_empty_confirm.is_some_and(|at| at.elapsed() < BIN_CONFIRM);
                    if armed {
                        self.bin_empty_confirm = None;
                        effects.push(UiEffect::EmptyRecycleBin);
                    } else {
                        self.bin_empty_confirm = Some(Instant::now());
                    }
                    self.dirty = true;
                }
                WidgetAction::KbdNext => {
                    let list = &self.kbd_layouts;
                    if list.len() > 1 {
                        let i = list.iter().position(|k| k.id == self.kbd_current).map_or(0, |i| (i + 1) % list.len());
                        let id = list[i].id;
                        self.kbd_current = id;
                        effects.push(UiEffect::SetKbdLayout(id));
                        self.dirty = true;
                    }
                }
                WidgetAction::KbdSelect(id) => {
                    if id != self.kbd_current {
                        self.kbd_current = id;
                        effects.push(UiEffect::SetKbdLayout(id));
                    }
                    self.dirty = true;
                }
                WidgetAction::OpenKbdSettings => effects.push(UiEffect::OpenSettings("ms-settings:regionlanguage")),
                WidgetAction::WifiRescan => effects.push(UiEffect::WifiRescan),
                WidgetAction::OpenBtSettings => effects.push(UiEffect::OpenSettings("ms-settings:bluetooth")),
                WidgetAction::ToggleBt => {
                    let on = !self.bt_shown_on();
                    self.bt_pending = Some((on, Instant::now()));
                    effects.push(UiEffect::SetBluetooth(on));
                    self.dirty = true;
                }
                WidgetAction::EndApp(i) => {
                    if let Some(a) = self.sysmon_rows.get(i).cloned() {
                        let armed = self
                            .pop_end_confirm
                            .as_ref()
                            .is_some_and(|(n, at)| *n == a.name && at.elapsed().as_secs_f32() <= 3.0);
                        if armed {
                            self.pop_end_confirm = None;
                            self.sysmon_rows.remove(i);
                            effects.push(UiEffect::EndApp(a.pids));
                        } else {
                            self.pop_end_confirm = Some((a.name, Instant::now()));
                        }
                        self.dirty = true;
                    }
                }
                WidgetAction::MediaPrev => effects.push(UiEffect::MediaCmd(MediaCommand::Previous)),
                WidgetAction::MediaToggle => {
                    effects.push(UiEffect::MediaCmd(MediaCommand::TogglePlay))
                }
                WidgetAction::MediaNext => effects.push(UiEffect::MediaCmd(MediaCommand::Next)),
                WidgetAction::MediaSwitch => {
                    effects.push(UiEffect::MediaCmd(MediaCommand::SwitchSession(1)))
                }
                WidgetAction::HideMedia => {
                    let id = self.media.raw_app_id.clone();
                    let armed = self
                        .media_hide_confirm
                        .take()
                        .is_some_and(|(a, at)| a == id && at.elapsed().as_secs_f32() <= 3.0);
                    if !armed {
                        self.media_hide_confirm = Some((id, Instant::now()));
                    } else if !self.config.media_hidden.iter().any(|h| h.id.eq_ignore_ascii_case(&id)) {
                        let name = if self.media.app_name.is_empty() {
                            id.clone()
                        } else {
                            self.media.app_name.clone()
                        };
                        self.config.media_hidden.push(crate::config::HiddenMedia { id, name });
                        effects.push(UiEffect::SaveConfig);
                    }
                    self.dirty = true;
                }
                WidgetAction::UnhideMedia(i) => {
                    if i < self.config.media_hidden.len() {
                        self.config.media_hidden.remove(i);
                        effects.push(UiEffect::SaveConfig);
                        self.dirty = true;
                    }
                }
                WidgetAction::ActivateMediaSource => {
                    effects.push(UiEffect::ActivateMediaSource);
                }
                WidgetAction::ToggleMute => effects.push(UiEffect::ToggleMute),
                WidgetAction::ToggleAudioPicker => {
                    self.audio_picker_open = !self.audio_picker_open;
                    self.config.show_audio_devices = self.audio_picker_open;
                    effects.push(UiEffect::SaveConfig);
                    self.picker_scroll_y = 0.0;
                    if self.audio_picker_open {
                        effects.push(UiEffect::RefreshAudio);
                    }
                }
                WidgetAction::SelectAudioDevice(id) => {
                    for d in &mut self.audio_devices {
                        d.is_default = d.id == id;
                    }
                    effects.push(UiEffect::SetAudioOutputDevice(id));
                }
                WidgetAction::SelectAudioInput(id) => {
                    for d in &mut self.audio_inputs {
                        d.is_default = d.id == id;
                    }
                    effects.push(UiEffect::SetAudioInputDevice(id));
                }
                WidgetAction::OpenStudio => {
                    self.expanded = true;
                    self.settings_open = true;
                    self.audio_picker_open = false;
                    self.scroll_y = 0.0;
                }
                WidgetAction::CloseStudio => {
                    self.settings_open = false;
                    self.focused_field = None;
                    effects.push(UiEffect::SetFocusable(false));
                }
                WidgetAction::CollapseAll => {
                    self.settings_open = false;
                    self.expanded = false;
                    self.audio_picker_open = false;
                    self.focused_field = None;
                    self.idle_trim_at = Some(Instant::now() + std::time::Duration::from_millis(1200));
                    effects.push(UiEffect::SetFocusable(false));
                }
                WidgetAction::SelectTab(tab) => {
                    self.studio_tab = tab;
                    self.scroll_y = 0.0;
                    (self.fonts, self.shades_open) = (None, None);
                }
                WidgetAction::TrimRam => effects.push(UiEffect::TrimRamNow),
                WidgetAction::ResetConfig => effects.push(UiEffect::ResetConfig),
                WidgetAction::SetTargetFpsAuto => {
                    self.config.target_fps = 0;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetMemoryMode(m) => {
                    self.config.memory_mode = m.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetFontSharpness(m) => {
                    self.config.font_sharpness = m.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetFontFamily(f) => {
                    self.config.font_family = f;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleFonts => {
                    self.fonts = if self.fonts.is_some() { None } else { Some(FontList::default()) };
                    self.reveal = self.fonts.is_some();
                }
                WidgetAction::ToggleShades(field) => {
                    self.shades_open = if self.shades_open == Some(field) { None } else { Some(field) };
                    self.reveal = self.shades_open.is_some();
                }
                WidgetAction::SetGlassPreset(p) => {
                    self.config.set_glass_preset(p);
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::Look(act) => effects.extend(self.look_action(act)),
                WidgetAction::SetBarStyle(id) => {
                    self.config.bar_style = id.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleClickOpen(key) => {
                    let list = &mut self.config.click_pills;
                    match list.iter().position(|p| p == key) {
                        Some(i) => {
                            list.remove(i);
                        }
                        None => list.push(key.to_string()),
                    }
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::BarOrderDrag(pill) => {
                    self.order_drag = Some(pill);
                    self.order_moved = false;
                }
                WidgetAction::SetAccent(hex) => {
                    self.config.accent_color = hex.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetTone(hex) => {
                    self.config.tone_color = hex.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetTextColor(hex) => {
                    self.config.text_color = hex.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetDateFormat(f) => {
                    self.config.date_format = f.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::Toggle(flag) => {
                    let v = flag(&mut self.config);
                    *v = !*v;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleLyrics => {
                    self.config.show_lyrics = !self.config.show_lyrics;
                    if self.config.show_lyrics {
                        self.sync_active_lyric(Instant::now(), 0.0);
                    }
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleLyricsIcon => {
                    self.config.lyrics_show_icon = !self.config.lyrics_show_icon;
                    self.lyric_cur_w = 0.0;
                    self.lyric_scroll_px = 0.0;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetLyricsIdleLines(n) => {
                    self.config.lyrics_idle_lines = n.clamp(1, 3);
                    self.lyric_cur_w = 0.0;
                    self.lyric_scroll_px = 0.0;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleLyricsDynamicWidth => {
                    self.config.lyrics_dynamic_width = !self.config.lyrics_dynamic_width;
                    self.lyric_cur_w = 0.0;
                    self.lyric_scroll_px = 0.0;
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetLyricsAlign(align) => {
                    self.config.lyrics_align = align.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetLyricsTransition(mode) => {
                    self.config.lyrics_transition = mode.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleAutoBtLyricsOffset => {
                    self.config.auto_bt_lyrics_offset = !self.config.auto_bt_lyrics_offset;
                    self.sync_active_lyric(Instant::now(), 0.0);
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::NudgeSongLyricOffset(delta) => {
                    if let Some(key) = self.active_song_offset_key() {
                        let cur = self
                            .config
                            .song_lyrics_offsets
                            .get(&key)
                            .copied()
                            .unwrap_or(0.0);
                        let next = ((cur + delta) * 10.0).round() / 10.0;
                        let clamped = next.clamp(-60.0, 60.0);
                        if clamped.abs() < 0.05 {
                            self.config.song_lyrics_offsets.remove(&key);
                        } else {
                            if !self.config.song_lyrics_offsets.contains_key(&key)
                                && self.config.song_lyrics_offsets.len() >= 200
                            {
                                if let Some(first_k) =
                                    self.config.song_lyrics_offsets.keys().next().cloned()
                                {
                                    self.config.song_lyrics_offsets.remove(&first_k);
                                }
                            }
                            self.config.song_lyrics_offsets.insert(key, clamped);
                        }
                        self.sync_active_lyric(Instant::now(), 0.0);
                        effects.push(UiEffect::SaveConfig);
                    }
                }
                WidgetAction::ResetSongLyricOffset => {
                    if let Some(key) = self.active_song_offset_key() {
                        if self.config.song_lyrics_offsets.remove(&key).is_some() {
                            self.sync_active_lyric(Instant::now(), 0.0);
                            effects.push(UiEffect::SaveConfig);
                        }
                    }
                }
                WidgetAction::SetVisualizerStyle(style) => {
                    self.config.visualizer_style = style.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetProgressStyle(style) => {
                    self.config.progress_style = style.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleCtrlClickThrough => {
                    self.config.ctrl_click_through = !self.config.ctrl_click_through;
                    if !self.config.ctrl_click_through {
                        self.ctrl_passthrough = false;
                    }
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::LockPc => effects.push(UiEffect::LockWorkstation),
                WidgetAction::Power(restart) => {
                    let armed = self
                        .power_confirm
                        .take()
                        .is_some_and(|(r, at)| r == restart && at.elapsed().as_secs_f32() <= 3.0);
                    if armed {
                        effects.push(UiEffect::Power(restart));
                    } else {
                        self.power_confirm = Some((restart, Instant::now()));
                    }
                }
                WidgetAction::ToggleMicMute => {
                    if let Some(ref mut m) = self.mic {
                        m.muted = !m.muted;
                    }
                    effects.push(UiEffect::ToggleMicMute);
                }
                WidgetAction::SelectExpandedPanel(panel) => {
                    self.audio_picker_open = false;
                    self.expanded_panel = panel;
                }
                WidgetAction::FocusToggleRun => {
                    self.focus_running = !self.focus_running;
                    self.focus_last_tick = Instant::now();
                }
                WidgetAction::FocusReset => {
                    self.focus_running = false;
                    self.focus_rem_secs = self.focus_total_secs;
                    self.focus_last_tick = Instant::now();
                }
                WidgetAction::FocusSetMinutes(mins) => {
                    let secs = mins.clamp(1, 120) * 60;
                    self.focus_total_secs = secs;
                    self.focus_rem_secs = secs;
                    self.focus_running = false;
                    self.focus_last_tick = Instant::now();
                }
                WidgetAction::ShelfOpenFile(idx) => {
                    // Press: dragging drags the file out (drop = paste); a plain click opens it.
                    self.shelf_press = Some((idx, x, y));
                }
                WidgetAction::ShelfDragFile(idx) => {
                    if let Some(p) = self.config.pinned_files.get(idx).cloned() {
                        effects.push(UiEffect::StartFileDragOut(p));
                    }
                }
                WidgetAction::ShelfRemoveFile(idx) => {
                    if idx < self.config.pinned_files.len() {
                        self.config.pinned_files.remove(idx);
                        effects.push(UiEffect::SaveConfig);
                    }
                }
                WidgetAction::ShelfClearAll => {
                    if !self.config.pinned_files.is_empty() {
                        self.config.pinned_files.clear();
                        effects.push(UiEffect::SaveConfig);
                    }
                }
                WidgetAction::OpenNotif => {
                    if let Some(n) = self.active_notif.take() {
                        self.notif_until = None;
                        effects.push(UiEffect::ActivateNotification(Box::new(n)));
                    }
                }
                WidgetAction::DismissNotif => {
                    self.active_notif = None;
                    self.notif_until = None;
                }
                WidgetAction::ToggleGhostMode => {
                    self.config.ghost_mode = !self.config.ghost_mode;
                    effects.push(UiEffect::ApplyGhostMode(self.config.ghost_mode));
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::ToggleStartWithWindows => {
                    self.config.start_with_windows = !self.config.start_with_windows;
                    effects.push(UiEffect::ApplyStartWithWindows(self.config.start_with_windows));
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::SetLanguage(code) => {
                    self.config.language = code.to_string();
                    effects.push(UiEffect::SaveConfig);
                }
                WidgetAction::FocusField(field) => {
                    if self.focused_field == Some(field) {
                        self.edit_press(x);
                    } else {
                        self.focused_field = Some(field);
                        let text = self.read_field_text(field);
                        self.edit = TextEdit::selected(text.trim_start_matches('#').to_string());
                        self.edit_was = text;
                        effects.push(UiEffect::SetFocusable(true));
                    }
                    self.edit_at = Instant::now();
                }
                WidgetAction::DragSlider { id, min, max } => {
                    self.active_slider = Some((id, rect, min, max));
                    self.apply_slider_pos(id, rect, min, max, x, &mut effects, false);
                }
            }
            self.dirty = true;
            return (effects, false);
        }

        // Clicking empty surface inside capsule arms free drag-anywhere
        // (short click without drag expands collapsed pill via on_pill_click on mouse-up!)
        let in_capsule = self.capsule_rect.contains(x, y);
        let drag_ok = in_capsule
            && (!self.expanded
                || self.show_now_playing()
                || (self.show_studio() && y <= self.capsule_rect.y + 48.0));
        (effects, drag_ok)
    }

    pub fn on_mouse_up(&mut self, x: f32) -> Vec<UiEffect> {
        let mut effects = Vec::new();
        self.edit_drag = false;
        if self.order_drag.take().is_some() {
            if std::mem::take(&mut self.order_moved) {
                effects.push(UiEffect::SaveConfig);
            }
            self.dirty = true;
        }
        if let Some((idx, _, _)) = self.shelf_press.take() {
            if let Some(p) = self.config.pinned_files.get(idx).cloned() {
                effects.push(UiEffect::OpenFilePath(p));
            }
        }
        if let Some((sid, rect, min, max)) = self.active_slider.take() {
            self.apply_slider_pos(sid, rect, min, max, x, &mut effects, true);
            if matches!(
                sid,
                SliderId::AnimSpeed
                    | SliderId::LyricsTransSpeed
                    | SliderId::LyricsOffset
                    | SliderId::LyricsBtOffset
                    | SliderId::FontScale
                    | SliderId::FontWeight
                    | SliderId::GlassOpacity
                    | SliderId::Specular
                    | SliderId::Shadow
                    | SliderId::HoverDelay
                    | SliderId::AutoCollapse
                    | SliderId::NotifDuration
                    | SliderId::IslandScale
                    | SliderId::BarSize
                    | SliderId::TextHue
                    | SliderId::AccentHue
                    | SliderId::ToneHue
                    | SliderId::Shade
                    | SliderId::ToneStrength
                    | SliderId::ToneLight
                    | SliderId::ArtStrength
            ) {
                effects.push(UiEffect::SaveConfig);
            }
            if !self.hovered && !self.settings_open && self.config.instant_collapse {
                self.expanded = false;
                self.audio_picker_open = false;
                self.idle_trim_at = Some(Instant::now() + std::time::Duration::from_millis(1200));
            }
            self.dirty = true;
        }
        effects
    }

    /// Turns wheel input into whole page/month steps (-1, 0 or 1; 1 = wheel up / swipe right).
    /// A classic mouse notch (a multiple of 120) steps once per notch as before. A precision
    /// touchpad sends a stream of small deltas plus inertia: those add up until a step is
    /// reached, and then the rest of that gesture is ignored until the fingers have been still
    /// for a moment, so one swipe flips exactly one page.
    fn wheel_step(&mut self, delta: i32) -> i32 {
        const GESTURE_GAP: std::time::Duration = std::time::Duration::from_millis(220);
        const TOUCH_STEP: i32 = 90;
        let now = Instant::now();
        let new_gesture = self
            .wheel_last
            .is_none_or(|t| now.saturating_duration_since(t) > GESTURE_GAP);
        self.wheel_last = Some(now);
        if new_gesture {
            self.wheel_acc = 0;
            self.wheel_flipped = false;
        }
        if delta == 0 {
            return 0;
        }
        if delta % 120 == 0 {
            self.wheel_acc = 0;
            self.wheel_flipped = false;
            return delta.signum();
        }
        if self.wheel_flipped {
            return 0;
        }
        if self.wheel_acc != 0 && self.wheel_acc.signum() != delta.signum() {
            self.wheel_acc = 0;
        }
        self.wheel_acc += delta;
        if self.wheel_acc.abs() >= TOUCH_STEP {
            let dir = self.wheel_acc.signum();
            self.wheel_acc = 0;
            self.wheel_flipped = true;
            return dir;
        }
        0
    }

    /// Volume points for a wheel delta: 4 per mouse notch as before, proportional (with the
    /// remainder carried over) for a touchpad's small deltas.
    fn wheel_volume_points(&mut self, delta: i32) -> i32 {
        if self.wheel_vol_acc != 0 && self.wheel_vol_acc.signum() != delta.signum() {
            self.wheel_vol_acc = 0;
        }
        self.wheel_vol_acc += delta;
        let points = self.wheel_vol_acc / 30;
        self.wheel_vol_acc -= points * 30;
        points
    }

    pub fn on_wheel(&mut self, delta: i32) -> Vec<UiEffect> {
        let mut effects = Vec::new();
        if self.cal_t > 0.5 && self.rem_panel.is_some_and(|p| p.contains(self.mouse_x, self.mouse_y)) {
            // Calendar popup, left side: the reminder list (a notch is about two rows; a touchpad
            // sends many small steps)
            let to = (self.rem_scroll_to - delta as f32 * 0.5).clamp(0.0, self.rem_scroll_max);
            if to != self.rem_scroll_to {
                self.rem_scroll_to = to;
                self.dirty = true;
            }
        } else if self.cal_hover && self.cal_t > 0.5 {
            // Calendar popup: wheel flips months
            let step = self.wheel_step(delta);
            if step != 0 {
                self.cal_shift_month(-step);
            }
        } else if let Some(f) = self.fonts.as_mut().filter(|f| f.rect.contains(self.mouse_x, self.mouse_y)) {
            // Three lines a notch
            f.scroll = (f.scroll - delta as f32 * 0.75).clamp(0.0, f.max_scroll());
            self.dirty = true;
        } else if self.show_studio() {
            self.scroll_y = (self.scroll_y - (delta as f32) * 0.35).clamp(0.0, self.max_scroll);
            self.dirty = true;
        } else if self.show_now_playing() {
            let (mx, my) = (self.mouse_x, self.mouse_y);
            let on_media = self.expanded_panel == ExpandedPanel::Media;
            let over = |pred: &dyn Fn(&WidgetAction) -> bool| {
                self.widgets
                    .iter()
                    .any(|w| pred(&w.action) && w.rect.contains(mx, my))
            };
            let over_picker = on_media
                && self.audio_picker_open
                && self.picker_max_scroll > 0.0
                && self.picker_list_rect.is_some_and(|r| r.contains(mx, my));
            let over_volume = on_media
                && over(&|a| {
                    matches!(
                        a,
                        WidgetAction::ToggleMute
                            | WidgetAction::DragSlider {
                                id: SliderId::Volume,
                                ..
                            }
                    )
                });
            let over_mic = on_media
                && over(&|a| {
                    matches!(
                        a,
                        WidgetAction::ToggleMicMute
                            | WidgetAction::DragSlider {
                                id: SliderId::MicVolume,
                                ..
                            }
                    )
                });
            if over_picker {
                self.picker_scroll_y = (self.picker_scroll_y - (delta as f32) * 0.35)
                    .clamp(0.0, self.picker_max_scroll);
                self.dirty = true;
            } else if over_volume {
                let step = self.wheel_volume_points(delta);
                if step != 0 {
                    effects.push(UiEffect::AdjustVolume(step));
                }
            } else if over_mic {
                let step = self.wheel_volume_points(delta);
                if let (Some(m), true) = (self.mic, step != 0) {
                    let level = (m.level as i32 + step).clamp(0, 100) as u32;
                    self.mic = Some(VolumeState { level, ..m });
                    effects.push(UiEffect::SetMicVolume(level));
                    self.dirty = true;
                }
            } else {
                let step = self.wheel_step(delta);
                if step != 0 {
                    self.cycle_expanded_panel(step < 0);
                }
            }
        } else {
            let step = self.wheel_volume_points(delta);
            if step != 0 {
                effects.push(UiEffect::AdjustVolume(step));
            }
        }
        effects
    }

    /// Horizontal wheel / two-finger sideways swipe: flips expanded pages (or calendar months).
    pub fn on_hwheel(&mut self, delta: i32) -> Vec<UiEffect> {
        if self.cal_t > 0.5 && self.rem_panel.is_some_and(|p| p.contains(self.mouse_x, self.mouse_y)) {
            // Scrolling the reminder list on a touchpad is never perfectly vertical
        } else if self.cal_hover && self.cal_t > 0.5 {
            let step = self.wheel_step(delta);
            if step != 0 {
                self.cal_shift_month(step);
            }
        } else if self.show_now_playing() && !self.show_studio() {
            let step = self.wheel_step(delta);
            if step != 0 {
                self.cycle_expanded_panel(step > 0);
            }
        }
        Vec::new()
    }

    /// Scroll wheel cycles expanded Island pages: Media <-> Shelf <-> Focus.
    fn cycle_expanded_panel(&mut self, forward: bool) {
        self.expanded_panel = match (self.expanded_panel, forward) {
            (ExpandedPanel::Media, true) => ExpandedPanel::Shelf,
            (ExpandedPanel::Shelf, true) => ExpandedPanel::Focus,
            (ExpandedPanel::Focus, true) => ExpandedPanel::Media,
            (ExpandedPanel::Media, false) => ExpandedPanel::Focus,
            (ExpandedPanel::Focus, false) => ExpandedPanel::Shelf,
            (ExpandedPanel::Shelf, false) => ExpandedPanel::Media,
        };
        self.dirty = true;
    }

    pub fn on_char(&mut self, ch: char) -> Vec<UiEffect> {
        let mut effects = Vec::new();
        if self.wifi_pw_focused {
            match ch {
                '\r' | '\n' => self.wifi_pw_connect(&mut effects),
                '\x1b' => {
                    self.wifi_pw_for = None;
                    self.wifi_pw.clear();
                    self.wifi_pw_unfocus(&mut effects);
                }
                '\x08' => {
                    self.wifi_pw.pop();
                }
                c if c.is_control() => return effects,
                c => {
                    if self.wifi_pw.chars().count() < 63 {
                        self.wifi_pw.push(c);
                    }
                }
            }
            self.dirty = true;
            return effects;
        }
        if self.rem_focused {
            match ch {
                '\r' | '\n' => self.rem_add(),
                '\x1b' => {
                    self.rem_unfocus(&mut effects);
                }
                '\x08' => {
                    self.rem_input.pop();
                }
                // Ctrl+Backspace: delete the last word
                '\x7f' => {
                    let keep = self.rem_input.trim_end().rfind(' ').map_or(0, |i| i + 1);
                    self.rem_input.truncate(keep);
                }
                c if c.is_control() => return effects,
                c => {
                    if self.rem_input.chars().count() < 80 {
                        self.rem_input.push(c);
                    }
                }
            }
            self.dirty = true;
            return effects;
        }
        let Some(field) = self.focused_field else {
            return effects;
        };
        if field == FieldId::LookCode {
            // Ctrl+V
            if ch == '\x16' {
                return vec![UiEffect::PasteLook];
            }
            if ch == '\r' {
                let code = std::mem::take(&mut self.edit);
                return self.paste_look(Some(code.text()));
            }
        }
        if ch == '\r' || ch == '\n' {
            self.commit_focused_field(&mut effects);
            effects.push(UiEffect::SetFocusable(false));
            self.dirty = true;
            return effects;
        }
        if ch == '\x1b' {
            if let Some(hex) = studio::normalize_hex(&self.edit_was).filter(|_| is_color(field)) {
                *self.color_mut(field) = hex;
            }
            self.focused_field = None;
            effects.push(UiEffect::SetFocusable(false));
            self.dirty = true;
            return effects;
        }
        match ch {
            '\x08' => self.edit.backspace(),
            '\x7f' => self.edit.backspace_word(),
            // Ctrl+A, C, V, X
            '\x01' => self.edit.select_all(),
            '\x16' => return vec![UiEffect::PasteText],
            '\x03' | '\x18' => {
                let text = self.edit.selected_text();
                if !text.is_empty() {
                    let hash = if is_color(field) && text.len() == 6 { "#" } else { "" };
                    effects.push(UiEffect::CopyText(format!("{hash}{text}")));
                    if ch == '\x18' {
                        self.edit.insert("");
                    }
                }
            }
            c if !self.field_takes(field, c) => return effects,
            c => self.type_char(field, c),
        }
        self.edited(field);
        effects
    }

    /// Whether `ch` may be typed in this box now.
    fn field_takes(&self, field: FieldId, ch: char) -> bool {
        let kept = self.edit.kept_chars();
        match field {
            FieldId::LookCode => ch.is_ascii_graphic() && kept < 400,
            FieldId::FontSearch => !ch.is_control() && kept < 40,
            f if is_color(f) => ch.is_ascii_hexdigit() && kept < 6,
            FieldId::AnimSpeed | FieldId::LyricsTransSpeed => (ch.is_ascii_digit() || ch == '.') && kept < 6,
            FieldId::LyricsOffset | FieldId::LyricsBtOffset => {
                (ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+')) && kept < 6
            }
            _ => ch.is_ascii_digit() && kept < 5,
        }
    }

    fn type_char(&mut self, field: FieldId, ch: char) {
        let ch = if is_color(field) { ch.to_ascii_uppercase() } else { ch };
        self.edit.insert(ch.encode_utf8(&mut [0; 4]));
    }

    /// The typed text changed: a whole colour code and a font's name show at once.
    fn edited(&mut self, field: FieldId) {
        self.edit_at = Instant::now();
        self.dirty = true;
        if is_color(field) && self.edit.text().len() == 6 {
            if let Some(hex) = studio::normalize_hex(self.edit.text()) {
                *self.color_mut(field) = hex;
            }
        } else if let (FieldId::FontSearch, Some(f)) = (field, &mut self.fonts) {
            f.search(self.edit.text());
        }
    }

    /// An arrow, Home, End or Delete. Whether a box took it.
    pub fn on_edit_key(&mut self, key: EditKey, shift: bool, ctrl: bool) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        self.edit.key(key, shift, ctrl);
        if key == EditKey::Delete {
            self.edited(field);
        }
        self.edit_at = Instant::now();
        self.dirty = true;
        true
    }

    /// Text pasted in the box being typed in. A colour may come as `#40A1FF`, `rgb(64, 161, 255)`
    /// or `hsl(209, 100%, 63%)`.
    pub fn paste_text(&mut self, text: &str) {
        let Some(field) = self.focused_field else {
            return;
        };
        if is_color(field) {
            let Some(hex) = studio::parse_color(text) else {
                return;
            };
            self.edit = TextEdit::selected(hex[1..].to_ascii_uppercase());
        } else {
            for c in text.trim().chars() {
                if self.field_takes(field, c) {
                    self.type_char(field, c);
                }
            }
        }
        self.edited(field);
    }

    /// The character boundary nearest to `x` in the box being typed in.
    fn edit_char_at(&self, x: f32) -> usize {
        let dist = |s: &f32| (s - x).abs();
        let near = self.edit_stops.iter().enumerate().min_by(|a, b| dist(a.1).total_cmp(&dist(b.1)));
        near.map_or(0, |(i, _)| i)
    }

    /// A press in the box already being typed in: puts the cursor there, twice quickly selects all.
    fn edit_press(&mut self, x: f32) {
        if self.edit_at.elapsed() < std::time::Duration::from_millis(400) {
            self.edit.select_all();
        } else {
            self.edit.go_to_char(self.edit_char_at(x), false);
            self.edit_drag = true;
        }
    }

    fn color_mut(&mut self, field: FieldId) -> &mut String {
        match field {
            FieldId::AccentColor => &mut self.config.accent_color,
            FieldId::ToneColor => &mut self.config.tone_color,
            _ => &mut self.config.text_color,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_slider_pos(
        &mut self,
        id: SliderId,
        rect: RectF,
        min: f32,
        max: f32,
        mouse_x: f32,
        effects: &mut Vec<UiEffect>,
        is_release: bool,
    ) {
        let ratio = ((mouse_x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
        let val = min + ratio * (max - min);
        match id {
            SliderId::Seek => {
                let eff_dur = if self.media.duration_secs > 0.0 {
                    self.media.duration_secs
                } else if self.has_expanded_lyrics() {
                    self.lyrics.duration_secs.unwrap_or(0.0)
                } else {
                    0.0
                };
                if eff_dur > 0.0 {
                    let target = (ratio as f64 * eff_dur).round();
                    self.display_pos_secs = target;
                    self.smtc_anchor = None;
                    self.last_pos_tick = Instant::now();
                    if is_release {
                        self.seek_hold_until =
                            Some(Instant::now() + std::time::Duration::from_millis(1200));
                        effects.push(UiEffect::MediaCmd(MediaCommand::Seek(target)));
                    }
                }
            }
            SliderId::MicVolume => {
                let lvl = val.round().clamp(0.0, 100.0) as u32;
                if let Some(ref mut m) = self.mic {
                    if m.level != lvl {
                        m.level = lvl;
                        if lvl > 0 {
                            m.muted = false;
                        }
                        effects.push(UiEffect::SetMicVolume(lvl));
                    }
                }
            }
            SliderId::Volume => {
                let lvl = val.round().clamp(0.0, 100.0) as u32;
                let next_muted = lvl == 0;
                if self.volume.level != lvl || self.volume.muted != next_muted {
                    self.volume = VolumeState {
                        level: lvl,
                        muted: next_muted,
                    };
                    effects.push(UiEffect::SetVolume(lvl));
                }
                if !self.expanded {
                    self.volume_hud_until =
                        Some(Instant::now() + std::time::Duration::from_millis(1600));
                }
            }
            SliderId::AnimSpeed => {
                self.config.animation_speed = ((val * 20.0).round() / 20.0).clamp(0.3, 2.0);
            }
            SliderId::LyricsTransSpeed => {
                self.config.lyrics_transition_speed = ((val * 20.0).round() / 20.0).clamp(0.3, 2.5);
            }
            SliderId::LyricsOffset => {
                self.config.lyrics_offset_secs = ((val * 10.0).round() / 10.0).clamp(-5.0, 5.0);
                self.sync_active_lyric(Instant::now(), 0.0);
            }
            SliderId::LyricsBtOffset => {
                self.config.lyrics_bt_offset_secs =
                    ((val * 10.0).round() / 10.0).clamp(-5.0, 5.0);
                self.sync_active_lyric(Instant::now(), 0.0);
            }
            SliderId::FontScale => {
                self.config.font_scale = (val.round() / 100.0).clamp(0.85, 1.35);
            }
            SliderId::FontWeight => {
                self.config.font_weight = (((val / 50.0).round() * 50.0).clamp(400.0, 700.0)) as u16;
            }
            SliderId::GlassOpacity => {
                self.config.glass_opacity = (val.round() / 100.0).clamp(0.20, 0.88);
            }
            SliderId::Specular => {
                self.config.specular_intensity = (val.round() / 100.0).clamp(0.0, 1.0);
            }
            SliderId::Shadow => {
                self.config.shadow_intensity = (val.round() / 100.0).clamp(0.0, 1.0);
            }
            SliderId::HoverDelay => {
                self.config.hover_open_delay_ms =
                    (((val / 10.0).round() * 10.0).clamp(0.0, 800.0)) as u32;
            }
            SliderId::AutoCollapse => {
                self.config.auto_collapse_ms =
                    (((val / 50.0).round() * 50.0).clamp(0.0, 6000.0)) as u32;
            }
            SliderId::NotifDuration => {
                let secs = val.round().clamp(2.0, 15.0) as u32;
                self.config.notif_duration_ms = secs * 1000;
            }
            SliderId::IslandScale => {
                self.config.scale = (val.round() / 100.0).clamp(0.85, 1.25);
            }
            SliderId::BarSize => {
                self.config.bar_size = (val.round() / 100.0).clamp(BAR_SIZE_MIN, BAR_SIZE_MAX);
            }
            SliderId::TextHue | SliderId::AccentHue | SliderId::ToneHue => self.apply_hue(id, val),
            SliderId::Shade => self.apply_shade(),
            SliderId::FontScroll => {
                let y = self.mouse_y;
                if let Some(f) = &mut self.fonts {
                    f.scroll_to((y - f.rect.y) / f.rect.h.max(1.0));
                }
            }
            SliderId::ArtStrength => {
                self.config.art_strength = (val.round() / 100.0).clamp(0.0, 2.0);
            }
            SliderId::ToneStrength => {
                self.config.tone_strength = (val.round() / 100.0).clamp(0.0, 1.0);
            }
            SliderId::ToneLight => {
                self.config.tone_light = (val.round() / 100.0).clamp(0.0, 1.0);
            }
        }
    }

    fn read_field_text(&self, field: FieldId) -> String {
        match field {
            FieldId::TargetFps => {
                if self.config.target_fps == 0 {
                    self.hardware.detected_refresh_hz.to_string()
                } else {
                    self.config.target_fps.to_string()
                }
            }
            FieldId::AnimSpeed => format!("{:.2}", self.config.animation_speed),
            FieldId::LyricsTransSpeed => format!("{:.2}", self.config.lyrics_transition_speed),
            FieldId::LyricsOffset => format!("{:.1}", self.config.lyrics_offset_secs),
            FieldId::LyricsBtOffset => format!("{:.1}", self.config.lyrics_bt_offset_secs),
            FieldId::FontScale => format!("{}", (self.config.font_scale * 100.0).round() as u32),
            FieldId::FontWeight => self.config.font_weight.to_string(),
            FieldId::GlassOpacity => {
                format!("{}", (self.config.glass_opacity * 100.0).round() as u32)
            }
            FieldId::Specular => {
                format!("{}", (self.config.specular_intensity * 100.0).round() as u32)
            }
            FieldId::Shadow => {
                format!("{}", (self.config.shadow_intensity * 100.0).round() as u32)
            }
            FieldId::HoverDelay => self.config.hover_open_delay_ms.to_string(),
            FieldId::AutoCollapse => self.config.auto_collapse_ms.to_string(),
            FieldId::NotifDuration => ((self.config.notif_duration_ms + 500) / 1000)
                .clamp(2, 15)
                .to_string(),
            FieldId::IslandScale => format!("{}", (self.config.scale * 100.0).round() as u32),
            FieldId::BarSize => format!("{}", (self.bar_size() * 100.0).round() as u32),
            FieldId::TextColor => self.config.text_color.to_ascii_uppercase(),
            FieldId::AccentColor => self.config.accent_color.to_ascii_uppercase(),
            FieldId::ToneColor => self.config.tone_color.to_ascii_uppercase(),
            FieldId::LookCode => String::new(),
            FieldId::FontSearch => self.fonts.as_ref().map_or(String::new(), |f| f.query.clone()),
            FieldId::ArtStrength => {
                format!("{}", (self.config.art_strength * 100.0).round() as u32)
            }
            FieldId::ToneStrength => {
                format!("{}", (self.config.tone_strength * 100.0).round() as u32)
            }
            FieldId::ToneLight => {
                format!("{}", (self.config.tone_light * 100.0).round() as u32)
            }
        }
    }

    fn commit_focused_field(&mut self, effects: &mut Vec<UiEffect>) {
        let Some(field) = self.focused_field.take() else {
            return;
        };
        let raw = self.edit.text().trim().to_string();
        let mut changed = true;

        match field {
            FieldId::TargetFps => {
                if let Ok(v) = raw.parse::<u32>() {
                    self.config.target_fps = if v == 0 { 0 } else { v.clamp(30, 500) };
                } else {
                    changed = false;
                }
            }
            FieldId::AnimSpeed => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.animation_speed = v.clamp(0.3, 2.0);
                } else {
                    changed = false;
                }
            }
            FieldId::LyricsTransSpeed => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.lyrics_transition_speed = v.clamp(0.3, 2.5);
                } else {
                    changed = false;
                }
            }
            FieldId::LyricsOffset => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.lyrics_offset_secs =
                        ((v * 10.0).round() / 10.0).clamp(-60.0, 60.0);
                    self.sync_active_lyric(Instant::now(), 0.0);
                } else {
                    changed = false;
                }
            }
            FieldId::LyricsBtOffset => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.lyrics_bt_offset_secs =
                        ((v * 10.0).round() / 10.0).clamp(-60.0, 60.0);
                    self.sync_active_lyric(Instant::now(), 0.0);
                } else {
                    changed = false;
                }
            }
            FieldId::FontScale => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.font_scale = (v / 100.0).clamp(0.85, 1.35);
                } else {
                    changed = false;
                }
            }
            FieldId::FontWeight => {
                if let Ok(v) = raw.parse::<u16>() {
                    self.config.font_weight = v.clamp(400, 700);
                } else {
                    changed = false;
                }
            }
            FieldId::GlassOpacity => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.glass_opacity = (v / 100.0).clamp(0.20, 0.88);
                } else {
                    changed = false;
                }
            }
            FieldId::Specular => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.specular_intensity = (v / 100.0).clamp(0.0, 1.0);
                } else {
                    changed = false;
                }
            }
            FieldId::Shadow => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.shadow_intensity = (v / 100.0).clamp(0.0, 1.0);
                } else {
                    changed = false;
                }
            }
            FieldId::HoverDelay => {
                if let Ok(v) = raw.parse::<u32>() {
                    self.config.hover_open_delay_ms = v.clamp(0, 1000);
                } else {
                    changed = false;
                }
            }
            FieldId::AutoCollapse => {
                if let Ok(v) = raw.parse::<u32>() {
                    self.config.auto_collapse_ms = v.clamp(0, 12000);
                } else {
                    changed = false;
                }
            }
            FieldId::NotifDuration => {
                if let Ok(v) = raw.parse::<u32>() {
                    self.config.notif_duration_ms = v.clamp(2, 15) * 1000;
                } else {
                    changed = false;
                }
            }
            FieldId::IslandScale => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.scale = (v / 100.0).clamp(0.85, 1.25);
                } else {
                    changed = false;
                }
            }
            FieldId::BarSize => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.bar_size = (v / 100.0).clamp(BAR_SIZE_MIN, BAR_SIZE_MAX);
                } else {
                    changed = false;
                }
            }
            // Used when pasted or on Enter only
            FieldId::LookCode | FieldId::FontSearch => changed = false,
            FieldId::ArtStrength => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.art_strength = (v / 100.0).clamp(0.0, 2.0);
                } else {
                    changed = false;
                }
            }
            FieldId::ToneStrength => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.tone_strength = (v / 100.0).clamp(0.0, 1.0);
                } else {
                    changed = false;
                }
            }
            FieldId::ToneLight => {
                if let Ok(v) = raw.parse::<f32>() {
                    self.config.tone_light = (v / 100.0).clamp(0.0, 1.0);
                } else {
                    changed = false;
                }
            }
            // Half a code changes nothing: the last whole one stays.
            FieldId::TextColor | FieldId::AccentColor | FieldId::ToneColor => {
                if let Some(hex) = studio::normalize_hex(&raw) {
                    *self.color_mut(field) = hex;
                }
            }
        }
        if changed {
            effects.push(UiEffect::SaveConfig);
        }
    }

    /// Renders a complete GPU Direct2D frame!
    pub fn render(&mut self, r: &mut NativeRenderer) {
        // Only the bar changed (clock, stats, pills): the open popup / calendar is the same as in
        // the last frames, so it stays out of this frame's repaint area (no GPU work for it).
        let popup_same = !self.dirty && !self.popup_animating();
        self.widgets.clear();
        self.hover_zones.clear();
        self.lyrics_stage_rect = None;

        // Decode updated album art lazily on GPU only when thumbnail_id changes,
        // filtering out temporary transparent-corner browser icons (Chrome/Edge logo flash!)
        // and holding the previous artwork cleanly until real artwork arrives!
        if self.media.thumbnail_id != self.art_id {
            self.art_id = self.media.thumbnail_id;
            if let Some(bytes) = self.media.thumbnail_bytes.take() {
                if let Some(decoded) = r.decode_art(&bytes) {
                    let is_browser = matches!(
                        self.media.app_name.as_str(),
                        "Chrome"
                            | "Edge"
                            | "Cốc Cốc"
                            | "Brave"
                            | "Opera"
                            | "Vivaldi"
                            | "Firefox"
                            | "Zen"
                    );
                    if !(is_browser && decoded.is_placeholder_icon) {
                        self.art = Some(decoded);
                    }
                }
            } else if self.media.thumbnail_id == 0 {
                self.art = None;
            }
        } else if self.media.thumbnail_bytes.is_some() {
            self.media.thumbnail_bytes = None;
        }
        // Top Bar notification chip: decode the sending app's logo once per notification.
        if let Some(ref n) = self.notif_chip {
            if self.notif_icon.as_ref().map(|(id, _)| *id) != Some(n.id) {
                let decoded = n.icon_png.as_ref().and_then(|b| r.decode_art(b));
                self.notif_icon = Some((n.id, decoded));
            }
        }

        // Measure dynamic idle pill width only when collapsed/idle inputs change (zero per-frame DirectWrite allocs!)
        if !self.show_studio() {
            let minute = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                / 60;
            let sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                self.media.has_session.hash(&mut h);
                self.config.show_media_in_idle.hash(&mut h);
                self.config.show_clock.hash(&mut h);
                self.config.clock_24h.hash(&mut h);
                self.config.show_sys_stats.hash(&mut h);
                self.config.show_battery.hash(&mut h);
                self.bar_mode.hash(&mut h);
                if self.bar_mode {
                    self.bar_island_room.to_bits().hash(&mut h);
                    self.config.language.hash(&mut h);
                    self.media.title.hash(&mut h);
                    self.media.artist.hash(&mut h);
                }
                self.stats.has_battery.hash(&mut h);
                self.stats.is_charging.hash(&mut h);
                self.stats.battery_held.hash(&mut h);
                self.stats.energy_saver.hash(&mut h);
                self.config.show_privacy_dots.hash(&mut h);
                self.stats.camera_active.hash(&mut h);
                self.stats.mic_active.hash(&mut h);
                self.stats.battery_percent.hash(&mut h);
                self.stats.cpu_percent.hash(&mut h);
                self.stats.ram_percent.hash(&mut h);
                self.focus_running.hash(&mut h);
                (if self.focus_running { self.focus_rem_secs } else { 0 }).hash(&mut h);
                (self.config.scale * 100.0).round().to_bits().hash(&mut h);
                (self.config.font_scale * 100.0).round().to_bits().hash(&mut h);
                self.config.font_family.hash(&mut h);
                minute.hash(&mut h);
                h.finish()
            };
            if sig != self.idle_width_sig {
                self.idle_width_sig = sig;
                self.update_idle_width(r);
            }

            // Compute Lyric Pill width: dynamic per-sentence spring OR fixed per-song longest line!
            if self.is_lyric_pill_active() {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                self.config.lyrics_show_icon.hash(&mut h);
                self.config.lyrics_idle_lines.hash(&mut h);
                self.config.lyrics_dynamic_width.hash(&mut h);
                self.config.lyrics_align.hash(&mut h);
                self.bar_island_room.to_bits().hash(&mut h);
                (self.lyrics.status as u8).hash(&mut h);
                self.lyrics.lines.len().hash(&mut h);
                self.lyrics.track_key.hash(&mut h);
                self.media.title.hash(&mut h);
                self.media.artist.hash(&mut h);
                // Always re-evaluate width & wrap state when active sentence changes!
                self.lyric_line_idx.hash(&mut h);
                self.lyric_is_real.hash(&mut h);
                self.lyric_cur_text.hash(&mut h);
                (self.config.scale * 100.0).round().to_bits().hash(&mut h);
                (self.config.font_scale * 100.0)
                    .round()
                    .to_bits()
                    .hash(&mut h);
                self.config.font_family.hash(&mut h);
                self.bar_mode.hash(&mut h);
                let lyr_sig = h.finish();
                if lyr_sig != self.lyric_pill_w_sig {
                    self.lyric_pill_w_sig = lyr_sig;
                    self.update_lyric_pill_width(r);
                }
            }
        }
        self.place_when_shown_again();

        let accent = Rgba::from_hex(&self.config.accent_color, 1.0);
        let crisp = self.config.font_sharpness != "smooth";
        let family = self.config.font_family.clone();
        let fscale = self.config.font_scale.clamp(0.85, 1.35);
        let base_w = self.config.font_weight.clamp(400, 700);

        let ink = studio::normalize_hex(&self.config.text_color)
            .map_or(Rgba::new(1.0, 1.0, 1.0, 1.0), |hex| Rgba::from_hex(&hex, 1.0));
        let tone = self.glass_tone();
        // Text nearly the colour of its glass is lost in it (0 = reads well, 1 = the same colour):
        // it turns paler, keeping its hue, and gets the rim.
        let contrast = tone.map_or(f32::MAX, |t| t.contrast(ink));
        let lost = if crisp { ((2.4 - contrast) / 0.8).clamp(0.0, 1.0) } else { 0.0 };
        r.set_ink(ink.paler(0.65 * lost));
        r.set_tone(tone, self.config.art_strength.clamp(0.0, 2.0));
        let pill_h = self.compact_pill_h(self.pill_scale());
        self.island_out = self.bar_mode
            && self.config.bar_style != "one"
            && self.bar_groups_shown()[1].contains(&P_MUSIC)
            && (self.expanded || self.show_studio() || self.capsule_rect.h > pill_h + 0.5);
        let grown_area = self.grow_middle_block(r);
        // A popup that stayed out of the last frames is not in the area they leave to redraw
        let popup_area = [
            self.cal_last_area.filter(|_| self.cal_rect.is_some()),
            self.pop_last_area.filter(|_| self.pop_rect.is_some()),
        ]
        .into_iter()
        .flatten()
        .filter(|_| !popup_same)
        .chain(grown_area)
        .reduce(union_rectf);
        r.begin_frame(if lost > 0.0 { "glow" } else { &self.config.font_sharpness }, popup_area);
        if !self.show_studio() {
            (self.fonts, self.shades_open) = (None, None);
        }

        let cx = self.capsule_rect.x;
        let cy = self.capsule_rect.y;
        let cw = self.capsule_rect.w;
        let ch = self.capsule_rect.h;
        let cr = self.cur_r;

        // Top Bar mode: bar bubble with the same collapsed-pill album-art tint as the Island.
        let bar_ambient = if self.config.ambient_glow && self.media.has_session {
            (self.art.as_ref(), 0.34)
        } else {
            (None, 0.0)
        };
        r.draw_bar(bar_ambient.0, bar_ambient.1);
        if !self.expanded && !self.is_spring_moving() {
            self.bar_island_left = Some(cx);
        }
        let blocks_area = self.render_bar_blocks(r, &family, fscale, accent);
        self.shown_again = false;
        let (ambient_art, ambient_opacity) =
            if self.config.ambient_glow && self.media.has_session && !self.show_studio() {
                let op = if self.show_now_playing() { 0.58 } else { 0.34 };
                (self.art.as_ref(), op)
            } else {
                (None, 0.0)
            };

        let pass_mul = if self.ctrl_passthrough {
            0.42
        } else {
            1.0
        };
        // Top Bar mode: the collapsed pill IS the bar (no second glass shell); the Island's own
        // glass fades in only as it grows out of the bar (expand / banners / Studio).
        let emerge = if self.island_out {
            // The middle block itself grows into what opens: no second glass over it.
            0.0
        } else if self.bar_mode {
            // Fully gone before the spring's slow tail (last 8 DIP), so the old pill frame never
            // lingers inside the bar while the popup settles back.
            let x = ((ch - pill_h - 8.0) / 28.0).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        } else {
            1.0
        };

        // Sync real-time DWM GPU Gaussian-blurred backdrop strictly to our morphing capsule!
        r.sync_backdrop(
            cx,
            cy,
            cw,
            ch,
            cr,
            &self.config.glass_preset,
            pass_mul * emerge,
        );

        if emerge > 0.005 {
            // Fade the whole (unchanged) glass shell as one layer while it grows out of the bar.
            let fading = emerge < 0.995;
            if fading {
                r.push_opacity_layer_in(emerge, (cx - 12.0, cy - 8.0, cw + 24.0, ch + 26.0));
            }
            r.draw_liquid_capsule(
                cx,
                cy,
                cw,
                ch,
                cr,
                &self.config.glass_preset,
                self.config.glass_opacity * pass_mul,
                self.config.specular_intensity * pass_mul,
                self.config.shadow_intensity * pass_mul,
                self.show_studio(),
                ambient_art,
                ambient_opacity * pass_mul,
            );
            if fading {
                r.pop_layer();
            }
        }

        // Clip interior cleanly inside capsule bounds
        r.push_rect_clip(cx + 2.0, cy + 2.0, (cw - 4.0).max(1.0), (ch - 4.0).max(1.0));

        let scale_now = self.config.scale.clamp(0.85, 1.25);
        let see_through = self.ctrl_passthrough && self.bar_mode;
        if see_through {
            r.push_opacity_layer_in(0.42, (cx, cy, cw, ch));
        }
        if self.show_studio() && ch > 230.0 {
            self.render_studio(r, cx, cy, cw, ch, accent, &family, fscale, base_w, crisp);
        } else if self.show_now_playing() && ch > (90.0 * scale_now) {
            self.render_now_playing(r, cx, cy, cw, ch, accent, &family, fscale, base_w, crisp);
            self.render_power_ask(r, &family, fscale);
        } else if self.show_vol_hud() && cw > 210.0 {
            self.render_volume_hud(r, cx, cy, cw, ch, accent, &family, fscale, crisp);
        } else if self.show_system_hud() && cw > 180.0 {
            self.render_system_hud(r, cx, cy, cw, ch, accent, &family, fscale, crisp);
        } else if self.show_notif_banner() && ch > 54.0 {
            self.render_notif_banner(r, cx, cy, cw, ch, &family, fscale, base_w, crisp);
        } else {
            self.render_idle_pill(r, cx, cy, cw, ch, accent, &family, fscale, base_w, crisp);
        }
        if see_through {
            r.pop_layer();
        }

        r.pop_rect_clip();
        let (dx, dy, dw, dh) = match self.render_notif_chip(r, &family, fscale, base_w, crisp) {
            Some(c) => {
                let x0 = cx.min(c.x);
                let y0 = cy.min(c.y);
                (x0, y0, (cx + cw).max(c.x + c.w) - x0, (cy + ch).max(c.y + c.h) - y0)
            }
            None => (cx, cy, cw, ch),
        };
        let cal_drawn = self.render_calendar(r, &family, fscale, crisp, accent);
        let cal_area = cal_drawn.filter(|_| !popup_same);
        let blocks_area = match (blocks_area, cal_area) {
            (Some(a), Some(b)) => Some(union_rectf(a, b)),
            (a, b) => a.or(b),
        };
        let pop_drawn = self.render_bar_pop(r, &family, fscale, crisp, accent);
        let pop_area = pop_drawn.filter(|_| !popup_same);
        // Island, chip, bar, calendar and popup as drawn (not only what changed), plus the
        // shadow margin the repaint area keeps below them.
        self.content_bottom = [
            Some(dy + dh),
            self.bar_rect.map(|b| b.y + b.h),
            cal_drawn.map(|c| c.y + c.h),
            pop_drawn.map(|p| p.y + p.h),
        ]
        .into_iter()
        .flatten()
        .fold(0.0, f32::max)
            + 20.0;
        let blocks_area = match (blocks_area, pop_area) {
            (Some(a), Some(b)) => Some(union_rectf(a, b)),
            (a, b) => a.or(b),
        };
        let (dx, dy, dw, dh) = match blocks_area {
            Some(b) => {
                let x0 = dx.min(b.x);
                let y0 = dy.min(b.y);
                (x0, y0, (dx + dw).max(b.x + b.w) - x0, (dy + dh).max(b.y + b.h) - y0)
            }
            None => (dx, dy, dw, dh),
        };
        self.apply_panel(r);
        r.end_frame_dirty(true, dx, dy, dw, dh);
        self.dirty = std::mem::take(&mut self.draw_again);
        self.bar_dirty = false;
    }

    /// The middle block in this frame, given it as it is on its own.
    fn middle_block(&self, own: BarBlock) -> BarBlock {
        if !self.island_out {
            return own;
        }
        own.grown_over(self.capsule_rect, self.cur_r, self.compact_pill_h(self.pill_scale()))
    }

    /// Grows the middle block's glass with the Island before anything is drawn: the glass fits
    /// what this very frame shows in it. Returns the area that changed.
    fn grow_middle_block(&mut self, r: &mut NativeRenderer) -> Option<RectF> {
        let own = self.bar_middle.filter(|_| self.island_out && self.bar_block_cur[1].is_some())?;
        let mut cur = self.bar_block_cur;
        cur[1] = Some(self.middle_block(own));
        let moved = blocks_moved_area(&self.bar_block_cur, &cur, RectF::default())?;
        self.set_blocks(r, cur, moved);
        Some(moved)
    }

    /// Takes the bar's glass blocks over and has `moved`, what that changes, repainted.
    fn set_blocks(&mut self, r: &mut NativeRenderer, blocks: [Option<BarBlock>; 3], moved: RectF) {
        self.bar_block_cur = blocks;
        r.set_bar_blocks(blocks);
        self.bar_repaint.add(moved);
    }

    /// Resolves `(prev2, prev, cur, next)` non-empty lyric texts around active playback time (0 allocs!).
    fn resolve_lyric_window(&self) -> (&str, &str, &str, &str) {
        let lines = &self.lyrics.lines;
        let find_prev_ne = |from: usize, skip: usize| -> &str {
            let mut rem = skip;
            for i in (0..from).rev() {
                let txt = lines[i].text.trim();
                if !txt.is_empty() {
                    if rem == 0 {
                        return txt;
                    }
                    rem -= 1;
                }
            }
            ""
        };
        let find_next_ne = |from_inclusive: usize, skip: usize| -> &str {
            let mut rem = skip;
            for l in lines.iter().skip(from_inclusive) {
                let txt = l.text.trim();
                if !txt.is_empty() {
                    if rem == 0 {
                        return txt;
                    }
                    rem -= 1;
                }
            }
            ""
        };

        if let Some(idx) = self.lyric_line_idx {
            let cur = lines.get(idx).map(|l| l.text.trim()).unwrap_or("");
            (
                find_prev_ne(idx, 1),
                find_prev_ne(idx, 0),
                cur,
                find_next_ne(idx + 1, 0),
            )
        } else {
            let total_delay =
                crate::lyrics::BASE_LYRIC_DELAY_SECS + self.effective_lyrics_offset();
            let next_start = lines
                .partition_point(|l| l.time_secs <= (self.display_pos_secs - total_delay).max(0.0));
            let intro_label = if !self.lyric_cur_text.is_empty() {
                self.lyric_cur_text.as_str()
            } else {
                self.media.title.trim()
            };
            (
                find_prev_ne(next_start, 1),
                find_prev_ne(next_start, 0),
                intro_label,
                find_next_ne(next_start, 0),
            )
        }
    }

    fn update_lyric_pill_width(&mut self, r: &mut NativeRenderer) {
        let s = self.pill_scale();
        let family = self.config.font_family.clone();
        let eff_fscale = self.config.font_scale.clamp(0.85, 1.35) * s;
        let active_sz = 12.8 * self.lyric_font_mul() * eff_fscale;
        let sub_sz = 11.0 * self.lyric_font_mul() * eff_fscale;

        let extra = if self.config.lyrics_show_icon {
            66.0 * s
        } else {
            40.0 * s
        };
        let min_w = if self.config.lyrics_show_icon {
            170.0 * s
        } else {
            145.0 * s
        };
        let max_w = if self.bar_mode {
            self.bar_island_room
        } else {
            (if self.config.lyrics_show_icon {
                480.0 * s
            } else {
                460.0 * s
            })
            .min(CANVAS_W - 24.0)
        };
        let max_text_w = (max_w - extra).max(150.0);
        let has_ready = self.has_expanded_lyrics();
        let cfg_lines = self.config.lyrics_idle_lines.clamp(1, 3);
        let vis_lines = if has_ready && self.lyric_is_real {
            cfg_lines
        } else {
            1
        };
        // Sleek horizontal column (`280 * eff_fscale` in 1-line mode, `258 * eff_fscale` in 2/3-line mode)
        // so medium 45-85 char lyrics ALWAYS stay on 2 balanced lines instead of splitting into 3!
        let base_col_w = (if cfg_lines == 1 {
            280.0 * eff_fscale
        } else {
            258.0 * eff_fscale
        })
        .min(max_text_w);

        // In Fixed Width mode, compute BOTH column width (preserving 2-line wraps & full font size!)
        // AND fixed box height ONCE per song so the card stays rock-solid!
        let col_w = if !self.config.lyrics_dynamic_width && has_ready {
            let song_sig = format!(
                "{}|{}|{}|{:.2}|{:.2}",
                self.lyrics.track_key,
                family,
                cfg_lines,
                eff_fscale,
                base_col_w
            );
            if self.lyric_fixed_song_key != song_sig || self.lyric_fixed_col_w < 10.0 {
                let non_empty: Vec<&str> = self
                    .lyrics
                    .lines
                    .iter()
                    .map(|l| l.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect();
                let active_wt = if cfg_lines == 1 { 600 } else { 700 };
                let active_sp = measure_space_width(r, &family, active_sz, active_wt);
                let mut widths: Vec<f32> = Vec::with_capacity(non_empty.len());
                let mut pass1_counts: Vec<u8> = Vec::with_capacity(non_empty.len());
                let mut min_preserve_wrap_w = 0.0f32;
                for &txt in &non_empty {
                    let blk = score_wrap_lyric_dp_with_space(
                        r, txt, base_col_w, max_text_w, &family, active_sz, active_wt, active_sp,
                    );
                    let lc = blk.lines.len().clamp(1, 4) as u8;
                    pass1_counts.push(lc);
                    let w = blk.widths.iter().copied().fold(0.0f32, f32::max);
                    if w > 1.0 {
                        widths.push(w);
                        // Preserve enough column width so sentences that fit on 2 balanced lines
                        // NEVER get squeezed into 3 short lines inside Fixed mode!
                        if blk.lines.len() >= 2 && w > min_preserve_wrap_w {
                            min_preserve_wrap_w = w;
                        }
                    }
                }
                let compact_w = if widths.is_empty() {
                    base_col_w
                } else {
                    widths.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let p90_idx = ((widths.len() - 1) * 9) / 10;
                    widths[p90_idx]
                        .max(min_preserve_wrap_w + 2.0)
                        .clamp((185.0 * eff_fscale).min(base_col_w), base_col_w)
                };

                // Precompute exact fixed height across every real 1/2/3-sentence window of the song
                let active_lh = (12.8 * self.lyric_font_mul() * eff_fscale * 1.15).max(14.0 * s);
                let sub_lh = (11.0 * self.lyric_font_mul() * eff_fscale * 1.15).max(12.5 * s);
                let sentence_gap = 7.5 * s;
                let fit_lim = compact_w.max(150.0 * s);
                let reuse_pass1 = (compact_w - base_col_w).abs() < 1.0;
                let act_counts: Vec<u8> = if reuse_pass1 {
                    pass1_counts
                } else {
                    let mut v = Vec::with_capacity(non_empty.len());
                    for &txt in &non_empty {
                        let ba = score_wrap_lyric_dp_with_space(
                            r, txt, compact_w, fit_lim, &family, active_sz, active_wt, active_sp,
                        );
                        v.push(ba.lines.len().clamp(1, 4) as u8);
                    }
                    v
                };
                let mut sub_counts: Vec<u8> = if cfg_lines >= 2 {
                    Vec::with_capacity(non_empty.len())
                } else {
                    Vec::new()
                };
                if cfg_lines >= 2 {
                    let sub_sp = measure_space_width(r, &family, sub_sz, 500);
                    for (i, &txt) in non_empty.iter().enumerate() {
                        if act_counts[i] == 1 {
                            sub_counts.push(1);
                        } else {
                            let bs = score_wrap_lyric_dp_with_space(
                                r, txt, compact_w, fit_lim, &family, sub_sz, 500, sub_sp,
                            );
                            sub_counts.push(bs.lines.len().clamp(1, 4) as u8);
                        }
                    }
                }
                let mut win_heights: Vec<f32> = Vec::with_capacity(non_empty.len());
                for i in 0..non_empty.len() {
                    let ah = (active_lh * act_counts[i] as f32).max(16.5 * s);
                    let wh = match cfg_lines {
                        3 => {
                            let ph = if i > 0 {
                                (sub_lh * sub_counts[i - 1] as f32).max(14.0 * s)
                            } else {
                                14.0 * s
                            };
                            let nh = if i + 1 < non_empty.len() {
                                (sub_lh * sub_counts[i + 1] as f32).max(14.0 * s)
                            } else {
                                14.0 * s
                            };
                            ph + sentence_gap + ah + sentence_gap + nh + 24.0 * s
                        }
                        2 => {
                            let nh = if i + 1 < non_empty.len() {
                                (sub_lh * sub_counts[i + 1] as f32).max(14.0 * s)
                            } else {
                                14.0 * s
                            };
                            ah + sentence_gap + nh + 24.0 * s
                        }
                        _ => {
                            let min_h = self.compact_pill_h(s);
                            (ah + 18.0 * s).max(min_h)
                        }
                    };
                    win_heights.push(wh);
                }
                let min_fixed_h = if cfg_lines == 1 {
                    self.compact_pill_h(s)
                } else {
                    40.0 * s
                };
                let fixed_h = if win_heights.is_empty() {
                    min_fixed_h
                } else {
                    win_heights
                        .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    // For 1-line mode use P95 + generous 86 DIP cap so 3-4 line rap bars NEVER crowd the border!
                    // For 2/3-line mode keep P80 so normal windows stay snug without tall voids.
                    let idx = if cfg_lines == 1 {
                        ((win_heights.len() - 1) * 19) / 20
                    } else {
                        ((win_heights.len() - 1) * 4) / 5
                    };
                    let max_cap = match cfg_lines {
                        3 => 132.0 * eff_fscale,
                        2 => 96.0 * eff_fscale,
                        _ => 86.0 * eff_fscale,
                    };
                    win_heights[idx].clamp(min_fixed_h, max_cap)
                };
                self.lyric_fixed_col_w = compact_w;
                self.lyric_fixed_h = fixed_h.min(CANVAS_H - 20.0).ceil();
                self.lyric_fixed_song_key = song_sig;
            }
            self.lyric_fixed_col_w
        } else {
            base_col_w
        };

        let mut max_line_w = 0.0f32;
        let mut prev_sub: u8 = 1;
        let mut active_sub: u8 = 1;
        let mut next_sub: u8 = 1;
        let active_wt = if vis_lines == 1 { 600 } else { 700 };

        if has_ready && self.lyric_is_real {
            let (prev2_txt, prev_txt, cur_txt, next_txt) = self.resolve_lyric_window();
            let prev2_s = prev2_txt.to_string();
            let prev_s = prev_txt.to_string();
            let cur_s = cur_txt.to_string();
            let next_s = next_txt.to_string();
            let prev_anim_s = self.lyric_prev_text.clone();

            let fit_lim = if self.config.lyrics_dynamic_width {
                max_text_w
            } else {
                col_w.max(140.0 * s)
            };

            let mut blk_cur =
                score_wrap_lyric_dp(r, &cur_s, col_w, fit_lim, &family, active_sz, active_wt);
            if self.bar_mode && vis_lines == 1 && blk_cur.lines.len() > 2 {
                blk_cur = wrap_lyric_two_lines(r, &cur_s, fit_lim, &family, active_sz, active_wt);
            }
            let cur_w = blk_cur.widths.iter().copied().fold(0.0f32, f32::max);
            active_sub = blk_cur.lines.len().clamp(1, 4) as u8;

            let blk_next = if vis_lines >= 2 && !next_s.is_empty() {
                score_wrap_lyric_dp(r, &next_s, col_w, fit_lim, &family, sub_sz, 500)
            } else {
                WrappedBlock::default()
            };
            let next_w = blk_next.widths.iter().copied().fold(0.0f32, f32::max);
            next_sub = blk_next.lines.len().clamp(1, 4) as u8;

            let blk_prev = if vis_lines >= 2 && !prev_s.is_empty() {
                let (psz, pwt) = if vis_lines == 2 {
                    (12.4 * eff_fscale, 700)
                } else {
                    (sub_sz, 500)
                };
                score_wrap_lyric_dp(r, &prev_s, col_w, fit_lim, &family, psz, pwt)
            } else {
                WrappedBlock::default()
            };
            let prev_w = if vis_lines >= 3 {
                blk_prev.widths.iter().copied().fold(0.0f32, f32::max)
            } else {
                0.0
            };
            prev_sub = blk_prev.lines.len().clamp(1, 4) as u8;

            let blk_prev2 = if vis_lines >= 3 && !prev2_s.is_empty() {
                score_wrap_lyric_dp(r, &prev2_s, col_w, fit_lim, &family, sub_sz, 500)
            } else {
                WrappedBlock::default()
            };

            let blk_prev_anim = if vis_lines == 1 && !prev_anim_s.is_empty() {
                let b =
                    score_wrap_lyric_dp(r, &prev_anim_s, col_w, fit_lim, &family, active_sz, 600);
                if self.bar_mode && b.lines.len() > 2 {
                    wrap_lyric_two_lines(r, &prev_anim_s, fit_lim, &family, active_sz, 600)
                } else {
                    b
                }
            } else {
                WrappedBlock::default()
            };

            self.lyric_cache_prev2 = blk_prev2;
            self.lyric_cache_prev = blk_prev;
            self.lyric_cache_cur = blk_cur;
            self.lyric_cache_next = blk_next;
            self.lyric_cache_prev_anim = blk_prev_anim;

            // Chromium Step C: shrink-wrap container tightly to `max(line_widths)` (zero empty right/left space!)
            if self.config.lyrics_dynamic_width {
                max_line_w = (cur_w.max(next_w).max(prev_w) + 2.0 * s).min(max_text_w);
            } else {
                max_line_w = (col_w.max(cur_w).max(next_w).max(prev_w) + 2.0 * s).min(max_text_w);
            }
        } else {
            self.lyric_cache_prev2 = WrappedBlock::default();
            self.lyric_cache_prev = WrappedBlock::default();
            self.lyric_cache_cur = WrappedBlock::default();
            self.lyric_cache_next = WrappedBlock::default();
            self.lyric_cache_prev_anim = WrappedBlock::default();
        }
        if max_line_w < 10.0 {
            // Fallback song title: NEVER 2-line wrap, NEVER truncate — expands cleanly or ping-pong scrolls!
            let fb = self.lyric_fallback_text();
            let w = r.measure_text_width(&fb, &family, active_sz, 600).ceil();
            max_line_w = (w + 10.0 * s).min(max_text_w);
            prev_sub = 1;
            active_sub = 1;
            next_sub = 1;
        }

        self.lyric_prev_sublines = prev_sub;
        self.lyric_active_sublines = active_sub;
        self.lyric_next_sublines = next_sub;
        self.lyric_pill_measured_w = (max_line_w + extra).clamp(min_w, max_w).ceil();
        self.lyric_cur_w = 0.0;
        self.lyric_scroll_px = 0.0;
    }

    /// Top Bar mode shows the clock, battery and CPU/RAM as their own pills inside the bar.
    fn idle_show_clock(&self) -> bool {
        self.config.show_clock && !self.bar_mode
    }

    fn idle_show_privacy(&self) -> bool {
        self.config.show_privacy_dots
            && !self.bar_mode
            && (self.stats.camera_active || self.stats.mic_active)
    }

    fn idle_show_battery(&self) -> bool {
        self.config.show_battery && !self.bar_mode
    }

    fn idle_show_sys(&self) -> bool {
        self.config.show_sys_stats && !self.bar_mode
    }

    fn update_idle_width(&mut self, r: &mut NativeRenderer) {
        let s = self.pill_scale();
        let family = self.config.font_family.clone();
        let fscale = self.config.font_scale.clamp(0.85, 1.35) * s;

        let has_media = self.shows_media();
        let has_bat = self.idle_show_battery() && self.stats.has_battery;
        let has_priv = self.idle_show_privacy();
        let has_focus = self.focus_running;
        let has_right = has_focus
            || self.idle_show_clock()
            || has_bat
            || self.idle_show_sys()
            || has_priv;

        // Compact minimal media group: album art + equalizer bars (song title hidden!)
        let thumb_sz = 22.0 * s;
        let eq_w = 16.5 * s;
        let media_gap = 8.0 * s;
        let left_w = if has_media {
            thumb_sz + media_gap + eq_w
        } else {
            0.0
        };
        // Top Bar: "title · artist" follows the album art + EQ (lyrics take over when available).
        let title = if self.media.has_session {
            self.media.title.trim()
        } else {
            i18n::tr(Lang::from_code(&self.config.language)).nothing_playing
        };
        // Room left beside the art, the EQ bars and the running focus timer (if any).
        let others = left_w + 28.0 * s + if has_focus { 90.0 * fscale } else { 0.0 };
        let max_w = (360.0 * s).min(self.bar_island_room.min(420.0) - others);
        let (title_str, artist_str, title_tw, title_content_w, title_w) =
            if has_media && self.bar_mode && !title.is_empty() && max_w >= 40.0 {
                let t_sz = 13.0 * fscale;
                let t = title.to_string();
                let tw = r.measure_text_width(&t, &family, t_sz, 600).ceil();
                let artist = if self.media.has_session { self.media.artist.trim() } else { "" };
                let (a, content) = if artist.is_empty() {
                    (None, tw)
                } else {
                    let a = format!("\u{00B7}  {artist}");
                    let aw = r.measure_text_width(&a, &family, t_sz, 500).ceil();
                    (Some(a), tw + 7.0 * s + aw)
                };
                (Some(t), a, tw, content, content.min(max_w))
            } else {
                (None, None, 0.0, 0.0, 0.0)
            };
        let title_overflow = title_content_w > title_w + 0.5;
        if title_str != self.idle_metrics.title_str || artist_str != self.idle_metrics.artist_str {
            self.title_marquee_t0 = Instant::now();
        }
        let left_w = if title_w > 0.0 {
            left_w + 10.0 * s + title_w
        } else {
            left_w
        };

        let focus_str = if has_focus {
            Some(format!(
                "{:02}:{:02}",
                self.focus_rem_secs / 60,
                self.focus_rem_secs % 60
            ))
        } else {
            None
        };
        let focus_w = focus_str
            .as_ref()
            .map(|t| {
                let w = r
                    .measure_text_width(t, &family, 12.2 * fscale, 700)
                    .max(r.measure_text_width("88:88", &family, 12.2 * fscale, 700));
                (w + 12.0 * s).ceil()
            })
            .unwrap_or(0.0);

        let clk_str = if self.idle_show_clock() {
            Some(format_clock_now(self.config.clock_24h))
        } else {
            None
        };
        let clk_w = clk_str
            .as_ref()
            .map(|t| {
                let tmpl = if self.config.clock_24h {
                    "88:88"
                } else {
                    "12:88 PM"
                };
                let w = r
                    .measure_text_width(t, &family, 13.0 * fscale, 600)
                    .max(r.measure_text_width(tmpl, &family, 13.0 * fscale, 600));
                (w + 2.0 * s).ceil()
            })
            .unwrap_or(0.0);

        let bat_str = if has_bat {
            Some(format!("{}%", self.stats.battery_percent))
        } else {
            None
        };
        let bat_txt_w = bat_str
            .as_ref()
            .map(|t| {
                r.measure_text_width(t, &family, 12.0 * fscale, 600)
                    .max(r.measure_text_width("100%", &family, 12.0 * fscale, 600))
                    .ceil()
            })
            .unwrap_or(0.0);
        let bat_icon_adv = (25.0 * s).round();
        let bat_w = if has_bat { bat_icon_adv + bat_txt_w } else { 0.0 };

        let sys_str = if self.idle_show_sys() {
            Some(format!("{}% \u{00B7} {}%", self.stats.cpu_percent, self.stats.ram_percent))
        } else {
            None
        };
        let sys_w = sys_str
            .as_ref()
            .map(|t| {
                let w = r
                    .measure_text_width(t, &family, 11.5 * fscale, 600)
                    .max(r.measure_text_width("99% \u{00B7} 99%", &family, 11.5 * fscale, 600));
                (w + 2.0 * s).ceil()
            })
            .unwrap_or(0.0);

        let priv_w = if has_priv {
            let dots = (self.stats.camera_active as usize) + (self.stats.mic_active as usize);
            (dots as f32 * 8.0 * s + (dots.saturating_sub(1) as f32) * 4.0 * s).ceil()
        } else {
            0.0
        };

        let gap_sm = (8.0 * s).round();
        let gap_md = (9.0 * s).round();
        let mut right_w = 0.0f32;
        let mut r_items = 0;
        if focus_w > 0.0 {
            right_w += focus_w;
            r_items += 1;
        }
        if clk_w > 0.0 {
            if r_items > 0 {
                right_w += gap_sm;
            }
            right_w += clk_w;
            r_items += 1;
        }
        if bat_w > 0.0 {
            if r_items > 0 {
                right_w += gap_md;
            }
            right_w += bat_w;
            r_items += 1;
        }
        if sys_w > 0.0 {
            if r_items > 0 {
                right_w += gap_sm;
            }
            right_w += sys_w;
            r_items += 1;
        }
        if priv_w > 0.0 {
            if r_items > 0 {
                right_w += gap_sm;
            }
            right_w += priv_w;
        }

        self.idle_metrics = IdleTextMetrics {
            focus_str,
            focus_w,
            clk_str,
            clk_w,
            bat_str,
            bat_txt_w,
            bat_w,
            sys_str,
            sys_w,
            priv_w,
            right_total: right_w,
            title_str,
            artist_str,
            title_tw,
            title_content_w,
            title_w,
            title_overflow,
        };

        let left_pad = if has_media { 9.0 * s } else { 14.0 * s };
        let right_pad = if has_priv { 11.0 * s } else { 14.0 * s };
        let group_gap = 12.0 * s;

        let total = if has_media && has_right {
            (left_pad + left_w + group_gap + right_w + right_pad).ceil()
        } else if has_media {
            (left_w + 18.0 * s).ceil()
        } else if has_right {
            (right_w + 28.0 * s).ceil()
        } else {
            (120.0 * s).ceil()
        };

        self.idle_measured_w = total.clamp(84.0, if self.bar_mode { 560.0 } else { 410.0 });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_idle_pill(
        &mut self,
        r: &mut NativeRenderer,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
        accent: Rgba,
        family: &str,
        fscale: f32,
        _base_w: u16,
        crisp: bool,
    ) {
        let s = self.pill_scale();
        let eff_fscale = fscale * s;
        let mid_y = cy + ch * 0.5;
        let mid_x = cx + cw * 0.5;

        let has_media = self.shows_media();
        let has_bat = self.idle_show_battery() && self.stats.has_battery;
        let has_priv = self.idle_show_privacy();
        let has_right = self.focus_running
            || self.idle_show_clock()
            || has_bat
            || self.idle_show_sys()
            || has_priv;

        let thumb_sz = 22.0 * s;
        let thumb_r = 10.0 * s;
        let media_gap = 8.0 * s;
        let eq_w = 16.5 * s;
        let left_w = thumb_sz + media_gap + eq_w;
        let left_pad = 9.0 * s;
        let group_gap = 12.0 * s;

        // Dedicated Fixed-Width Compact Live Synced Lyrics Pill:
        // Auto-split sentences centered cleanly inside the pill; optional album art icon on left
        // (hides EQ bars & all right-side status widgets as requested!).
        if self.is_lyric_pill_active() {
            let (tx, tw) = if self.config.lyrics_show_icon {
                let art_x = cx + left_pad;
                let ty = mid_y - thumb_sz * 0.5;
                if let Some(ref art) = self.art {
                    r.draw_art_cover(art, art_x, ty, thumb_sz, thumb_sz, thumb_r);
                } else {
                    r.fill_rounded_rect(
                        art_x,
                        ty,
                        thumb_sz,
                        thumb_sz,
                        thumb_r,
                        Rgba::new(1.0, 1.0, 1.0, 0.14),
                    );
                    draw_music_icon(r, art_x + thumb_sz * 0.5, mid_y, 5.5 * s, accent);
                }
                let start = art_x + thumb_sz + 11.0 * s;
                (start, (cx + cw - 18.0 * s - start).max(24.0))
            } else {
                // Generous 20 DIP horizontal inset so 1-line & multi-line text never feels cramped near borders!
                let pad_x = 20.0 * s;
                (cx + pad_x, (cw - pad_x * 2.0).max(24.0))
            };
            let font_sz = 12.8 * self.lyric_font_mul() * eff_fscale;
            let lyr_align = self.lyric_text_align();
            let vis_lines = if self.has_expanded_lyrics() && self.lyric_is_real {
                self.config.lyrics_idle_lines.clamp(1, 3)
            } else {
                1
            };

            // Multi-line compact mode (2 or 3 rolling lines inside the collapsed pill — ZERO per-frame DirectWrite measuring!)
            if vis_lines >= 2 {
                let t = self.lyric_anim.clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - t).powi(3);
                // Clip strictly inside the flat vertical region so scrolling lines NEVER poke into rounded corner arcs!
                r.push_rect_clip(tx, cy + 10.0 * s, tw, (ch - 20.0 * s).max(1.0));

                let active_lh = (12.8 * self.lyric_font_mul() * eff_fscale * 1.15).max(14.0 * s);
                let sub_lh = (11.0 * self.lyric_font_mul() * eff_fscale * 1.15).max(12.5 * s);
                let sentence_gap = 7.5 * s;

                if vis_lines == 2 {
                    let active_h = (active_lh * self.lyric_active_sublines.clamp(1, 4) as f32)
                        .max(16.5 * s);
                    let next_h =
                        (sub_lh * self.lyric_next_sublines.clamp(1, 4) as f32).max(14.0 * s);
                    let avail_h = (ch - 20.0 * s).max(24.0);
                    let gap = if active_h + sentence_gap + next_h > avail_h {
                        (avail_h - active_h - next_h).clamp(2.5 * s, sentence_gap)
                    } else {
                        sentence_gap
                    };
                    let total_h = active_h + gap + next_h;
                    let top_y = cy + (ch - total_h) * 0.5;
                    let shift = (18.0 * s) * (1.0 - ease);
                    if t < 0.999 && !self.lyric_cache_prev.lines.is_empty() {
                        let a = 0.96 * (1.0 - ease);
                        if a > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_prev,
                                tx,
                                top_y - active_lh - gap + shift,
                                tw,
                                active_lh,
                                family,
                                700,
                                Rgba::new(1.0, 1.0, 1.0, a),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                    if !self.lyric_cache_cur.lines.is_empty() {
                        let a = 0.46 + (0.98 - 0.46) * ease;
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            top_y + shift,
                            tw,
                            active_h,
                            family,
                            700,
                            Rgba::new(1.0, 1.0, 1.0, a),
                            lyr_align,
                            crisp,
                        );
                    }
                    if !self.lyric_cache_next.lines.is_empty() {
                        let a = 0.46 * ease;
                        if a > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_next,
                                tx,
                                top_y + active_h + gap + shift,
                                tw,
                                next_h,
                                family,
                                500,
                                Rgba::new(1.0, 1.0, 1.0, a),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                } else {
                    let prev_h =
                        (sub_lh * self.lyric_prev_sublines.clamp(1, 4) as f32).max(14.0 * s);
                    let active_h = (active_lh * self.lyric_active_sublines.clamp(1, 4) as f32)
                        .max(16.5 * s);
                    let next_h =
                        (sub_lh * self.lyric_next_sublines.clamp(1, 4) as f32).max(14.0 * s);
                    let avail_h = (ch - 20.0 * s).max(36.0);
                    let content_h = prev_h + active_h + next_h;
                    let gap = if content_h + sentence_gap * 2.0 > avail_h {
                        ((avail_h - content_h) * 0.5).clamp(2.5 * s, sentence_gap)
                    } else {
                        sentence_gap
                    };
                    let total_h = content_h + gap * 2.0;
                    let top_y = cy + (ch - total_h) * 0.5;
                    let prev_y = top_y;
                    let active_y = prev_y + prev_h + gap;
                    let next_y = active_y + active_h + gap;
                    let shift = (18.0 * s) * (1.0 - ease);
                    if t < 0.999 && !self.lyric_cache_prev2.lines.is_empty() {
                        let a = 0.34 * (1.0 - ease).powi(3);
                        if a > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_prev2,
                                tx,
                                prev_y - sub_lh - gap + shift,
                                tw,
                                sub_lh,
                                family,
                                500,
                                Rgba::new(1.0, 1.0, 1.0, a),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                    if !self.lyric_cache_prev.lines.is_empty() {
                        let a = 0.38 + (0.96 - 0.38) * (1.0 - ease);
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_prev,
                            tx,
                            prev_y + shift,
                            tw,
                            prev_h,
                            family,
                            500,
                            Rgba::new(1.0, 1.0, 1.0, a),
                            lyr_align,
                            crisp,
                        );
                    }
                    if !self.lyric_cache_cur.lines.is_empty() {
                        let a = 0.44 + (0.98 - 0.44) * ease;
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            active_y + shift,
                            tw,
                            active_h,
                            family,
                            700,
                            Rgba::new(1.0, 1.0, 1.0, a),
                            lyr_align,
                            crisp,
                        );
                    }
                    if !self.lyric_cache_next.lines.is_empty() {
                        let a = 0.44 * ease;
                        if a > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_next,
                                tx,
                                next_y + shift,
                                tw,
                                next_h,
                                family,
                                500,
                                Rgba::new(1.0, 1.0, 1.0, a),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                }
                r.pop_rect_clip();
                return;
            }

            // Fallback song title (intro / instrumental break in 1-line mode):
            // NEVER 2-line wrap, NEVER truncate with "..."! Full width or smooth ping-pong scroll!
            if !self.lyric_is_real {
                let fb_owned;
                let fb: &str = if self.lyric_cur_text.is_empty() {
                    fb_owned = self.lyric_fallback_text();
                    &fb_owned
                } else {
                    self.lyric_cur_text.as_str()
                };
                let fb_sig = hash_measure_sig(fb, family, font_sz, 600);
                let fb_w = if self.fb_lyr_w_sig == fb_sig {
                    self.fb_lyr_w
                } else {
                    let w = r.measure_text_width(fb, family, font_sz, 600).ceil();
                    self.fb_lyr_w_sig = fb_sig;
                    self.fb_lyr_w = w;
                    w
                };
                let ov = (fb_w - tw + 8.0).max(0.0);
                self.lyric_overflow_px = ov;
                r.push_rect_clip(tx, cy + 2.0, tw, (ch - 4.0).max(1.0));
                if ov > 0.5 {
                    let off = ping_pong_offset(self.title_marquee_secs, ov, 26.0 * s);
                    r.draw_text(
                        fb,
                        tx - off,
                        cy,
                        fb_w + 24.0,
                        ch,
                        family,
                        font_sz,
                        600,
                        Rgba::new(1.0, 1.0, 1.0, 0.78),
                        TextAlign::Left,
                        crisp,
                    );
                } else {
                    let box_w = tw.max(fb_w + 16.0);
                    let draw_x = match lyr_align {
                        TextAlign::Left => tx,
                        TextAlign::Right => tx + tw - box_w,
                        TextAlign::Center => tx - (box_w - tw) * 0.5,
                    };
                    r.draw_text(
                        fb,
                        draw_x,
                        cy,
                        box_w,
                        ch,
                        family,
                        font_sz,
                        600,
                        Rgba::new(1.0, 1.0, 1.0, 0.78),
                        lyr_align,
                        crisp,
                    );
                }
                r.pop_rect_clip();
                return;
            }

            // Compact 1-line mode (uses cached DP-wrapped lines — ZERO per-frame DirectWrite measuring!)
            self.lyric_overflow_px = 0.0;
            self.lyric_scroll_px = 0.0;
            let t = self.lyric_anim.clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t).powi(4);
            let trans = self.config.lyrics_transition.as_str();
            let base_alpha = if self.lyric_is_real { 0.96 } else { 0.72 };

            let clip_in = if self.bar_mode { 1.0 * s } else { 6.0 * s };
            r.push_rect_clip(tx, cy + clip_in, tw, (ch - clip_in * 2.0).max(1.0));
            match trans {
                "none" => {
                    if !self.lyric_cache_cur.lines.is_empty() {
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            cy,
                            tw,
                            ch,
                            family,
                            600,
                            Rgba::new(1.0, 1.0, 1.0, base_alpha),
                            lyr_align,
                            crisp,
                        );
                    }
                }
                "slide" => {
                    let slide_dist = 6.5 * s;
                    if t < 0.999 && !self.lyric_cache_prev_anim.lines.is_empty() {
                        let out_alpha = 0.92 * (1.0 - ease).powf(1.3);
                        if out_alpha > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_prev_anim,
                                tx,
                                cy - slide_dist * ease,
                                tw,
                                ch,
                                family,
                                600,
                                Rgba::new(1.0, 1.0, 1.0, out_alpha),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                    if !self.lyric_cache_cur.lines.is_empty() {
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            cy + slide_dist * (1.0 - ease),
                            tw,
                            ch,
                            family,
                            600,
                            Rgba::new(1.0, 1.0, 1.0, base_alpha * ease),
                            lyr_align,
                            crisp,
                        );
                    }
                }
                "wipe" => {
                    if t < 0.999 && !self.lyric_cache_prev_anim.lines.is_empty() {
                        let out_alpha = 0.70 * (1.0 - ease).powf(1.5);
                        if out_alpha > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_prev_anim,
                                tx,
                                cy,
                                tw,
                                ch,
                                family,
                                600,
                                Rgba::new(1.0, 1.0, 1.0, out_alpha),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                    if !self.lyric_cache_cur.lines.is_empty() {
                        let reveal_w = (tw * ease).max(1.0);
                        r.push_rect_clip(tx, cy + 2.0, reveal_w, (ch - 4.0).max(1.0));
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            cy,
                            tw,
                            ch,
                            family,
                            600,
                            Rgba::new(1.0, 1.0, 1.0, base_alpha * (0.25 + 0.75 * ease)),
                            lyr_align,
                            crisp,
                        );
                        r.pop_rect_clip();
                    }
                }
                "karaoke" => {
                    if !self.lyric_cache_cur.lines.is_empty() {
                        // Dim base layer for unsung portion
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            cy,
                            tw,
                            ch,
                            family,
                            600,
                            Rgba::new(1.0, 1.0, 1.0, 0.36),
                            lyr_align,
                            crisp,
                        );
                        // Bright accent-tinted highlight swept SEQUENTIALLY line-by-line (line 1 -> line 2 -> ...)
                        let kp = self.karaoke_progress();
                        if kp > 0.002 {
                            let glow_col = Rgba::new(
                                (0.78 + accent.r * 0.22).min(1.0),
                                (0.78 + accent.g * 0.22).min(1.0),
                                (0.78 + accent.b * 0.22).min(1.0),
                                base_alpha,
                            );
                            draw_wrapped_block_karaoke(
                                r,
                                &self.lyric_cache_cur,
                                tx,
                                cy,
                                tw,
                                ch,
                                family,
                                600,
                                glow_col,
                                lyr_align,
                                crisp,
                                kp,
                            );
                        }
                    }
                }
                _ => {
                    // Default "fade": silky zero-jitter pure crossfade!
                    if t < 0.999 && !self.lyric_cache_prev_anim.lines.is_empty() {
                        let out_alpha = 0.92 * (1.0 - ease).powf(1.4);
                        if out_alpha > 0.02 {
                            draw_wrapped_block(
                                r,
                                &self.lyric_cache_prev_anim,
                                tx,
                                cy,
                                tw,
                                ch,
                                family,
                                600,
                                Rgba::new(1.0, 1.0, 1.0, out_alpha),
                                lyr_align,
                                crisp,
                            );
                        }
                    }
                    if !self.lyric_cache_cur.lines.is_empty() {
                        draw_wrapped_block(
                            r,
                            &self.lyric_cache_cur,
                            tx,
                            cy,
                            tw,
                            ch,
                            family,
                            600,
                            Rgba::new(1.0, 1.0, 1.0, base_alpha * ease),
                            lyr_align,
                            crisp,
                        );
                    }
                }
            }
            r.pop_rect_clip();
            return;
        }

        let viz_style = self.config.visualizer_style.clone();
        let viz_bars = self.viz_smooth;
        let spec_beat = self.spectrum_beat;
        let draw_media_group = |r: &mut NativeRenderer,
                                start_x: f32,
                                art: Option<&DecodedArt>,
                                is_playing: bool,
                                eq_phase: f32| {
            let ty = mid_y - thumb_sz * 0.5;
            if let Some(art) = art {
                r.draw_art_cover(art, start_x, ty, thumb_sz, thumb_sz, thumb_r);
            } else {
                r.fill_rounded_rect(
                    start_x,
                    ty,
                    thumb_sz,
                    thumb_sz,
                    thumb_r,
                    Rgba::new(1.0, 1.0, 1.0, 0.14),
                );
                draw_music_icon(r, start_x + thumb_sz * 0.5, mid_y, 5.5 * s, accent);
            }
            draw_visualizer_scaled(
                r,
                start_x + thumb_sz + media_gap,
                mid_y,
                s,
                is_playing,
                eq_phase,
                &viz_style,
                &viz_bars,
                spec_beat,
                accent,
            );
        };

        // Reuse pre-measured strings & widths from `update_idle_width` (ZERO DirectWrite layout allocs/frame!)
        // Anchor all compact status items to one unified integer origin & fixed compact pill height band
        // so numbers NEVER jitter relative to each other or vertically during expand/collapse morphs!
        let pill_h = self.compact_pill_h(s).round();
        let idle_alpha = if ch > pill_h + 2.0 {
            (1.0 - ((ch - pill_h) / 36.0).clamp(0.0, 1.0)).powf(1.4)
        } else if ch < pill_h - 2.0 {
            ((ch - 20.0) / (pill_h - 22.0).max(1.0)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if idle_alpha <= 0.02 {
            return;
        }
        let text_y = (mid_y - pill_h * 0.5).round();
        let locked_mid_y = text_y + pill_h * 0.5;
        let gap_sm = (8.0 * s).round();
        let gap_md = (9.0 * s).round();
        let bat_icon_adv = (25.0 * s).round();
        let right_total = self.idle_metrics.right_total;
        // Top Bar: slow marquee for a long "title · artist" — starts scrolling after a short
        // rest, then rests at the start between loops.
        let title_off = if self.idle_title_scrolling() {
            let m0 = &self.idle_metrics;
            let speed = 26.0 * s;
            let cycle = m0.title_content_w + TITLE_LOOP_GAP * s;
            let hold = 1.8;
            let period = hold + cycle / speed;
            let el = (self.title_marquee_t0.elapsed().as_secs_f32() + (hold - MARQUEE_FIRST_REST))
                % period;
            if el < hold {
                0.0
            } else {
                ((el - hold) * speed).min(cycle)
            }
        } else {
            self.title_marquee_t0 = Instant::now();
            0.0
        };
        let m = &self.idle_metrics;
        let playing_a = if self.media.has_session { 0.94 } else { 0.62 };
        let art = self.art.as_ref().filter(|_| self.media.has_session);
        let is_playing = self.media.has_session && self.media.is_playing;

        let draw_right_group = |r: &mut NativeRenderer, raw_rx: f32| {
            let mut rx = raw_rx.round();
            if let Some(ref f_txt) = m.focus_str {
                let bh = (18.0 * s).min(pill_h - 8.0).max(14.0).round();
                let by = (locked_mid_y - bh * 0.5).round();
                r.fill_rounded_rect(
                    rx,
                    by,
                    m.focus_w,
                    bh,
                    bh * 0.5,
                    Rgba::new(1.0, 1.0, 1.0, 0.14 * idle_alpha),
                );
                r.draw_rounded_rect(
                    rx,
                    by,
                    m.focus_w,
                    bh,
                    bh * 0.5,
                    1.0,
                    Rgba::new(1.0, 1.0, 1.0, 0.34 * idle_alpha),
                );
                r.draw_text(
                    f_txt,
                    rx,
                    by,
                    m.focus_w,
                    bh,
                    family,
                    11.5 * eff_fscale,
                    700,
                    accent.with_alpha(accent.a * idle_alpha),
                    TextAlign::Center,
                    crisp,
                );
                rx += m.focus_w + gap_sm;
            }
            if let Some(ref clk) = m.clk_str {
                r.draw_text(
                    clk,
                    rx,
                    text_y,
                    m.clk_w + 4.0,
                    pill_h,
                    family,
                    13.0 * eff_fscale,
                    600,
                    Rgba::new(1.0, 1.0, 1.0, 0.96 * idle_alpha),
                    TextAlign::Left,
                    crisp,
                );
                rx += m.clk_w + gap_md;
            }
            if let Some(ref bat) = m.bat_str {
                if idle_alpha > 0.25 {
                    draw_battery_icon(
                        r,
                        rx,
                        locked_mid_y,
                        s,
                        Battery::of(&self.stats),
                    );
                }
                let bat_col = Battery::of(&self.stats).color();
                let bat_col = bat_col.with_alpha(bat_col.a * idle_alpha);
                r.draw_text(
                    bat,
                    rx + bat_icon_adv,
                    text_y,
                    m.bat_txt_w + 4.0,
                    pill_h,
                    family,
                    12.0 * eff_fscale,
                    600,
                    bat_col,
                    TextAlign::Left,
                    crisp,
                );
                rx += m.bat_w + gap_sm;
            }
            if let Some(ref sys) = m.sys_str {
                r.draw_text(
                    sys,
                    rx,
                    text_y,
                    m.sys_w + 4.0,
                    pill_h,
                    family,
                    11.5 * eff_fscale,
                    600,
                    Rgba::new(1.0, 1.0, 1.0, 0.85 * idle_alpha),
                    TextAlign::Left,
                    crisp,
                );
                rx += m.sys_w + gap_sm;
            }
            if has_priv && m.priv_w > 0.0 {
                let mut dx = rx + (4.0 * s).round();
                if self.stats.camera_active {
                    r.fill_circle(dx, locked_mid_y, 5.2 * s, Rgba::u8(34, 197, 94, 0.28 * idle_alpha));
                    r.fill_circle(dx, locked_mid_y, 3.1 * s, Rgba::u8(34, 197, 94, idle_alpha));
                    dx += (12.0 * s).round();
                }
                if self.stats.mic_active {
                    r.fill_circle(dx, locked_mid_y, 5.2 * s, Rgba::u8(251, 146, 60, 0.28 * idle_alpha));
                    r.fill_circle(dx, locked_mid_y, 3.1 * s, Rgba::u8(251, 146, 60, idle_alpha));
                }
            }
        };

        // Top Bar: song title right after the album art + EQ.
        let title_extra = if m.title_w > 0.0 {
            10.0 * s + m.title_w
        } else {
            0.0
        };
        let draw_title = |r: &mut NativeRenderer, media_x: f32| {
            if let Some(ref t) = m.title_str {
                let tx = media_x + left_w + 10.0 * s;
                let line = |r: &mut NativeRenderer, x0: f32| {
                    r.draw_text_px(
                        t,
                        x0,
                        text_y,
                        m.title_tw + 40.0,
                        pill_h,
                        family,
                        13.0 * eff_fscale,
                        600,
                        Rgba::new(1.0, 1.0, 1.0, playing_a * idle_alpha),
                        TextAlign::Left,
                        crisp,
                    );
                    if let Some(ref a) = m.artist_str {
                        r.draw_text_px(
                            a,
                            x0 + m.title_tw + 7.0 * s,
                            text_y,
                            m.title_content_w + 40.0,
                            pill_h,
                            family,
                            13.0 * eff_fscale,
                            500,
                            Rgba::new(1.0, 1.0, 1.0, 0.62 * idle_alpha),
                            TextAlign::Left,
                            crisp,
                        );
                    }
                };
                r.push_rect_clip(tx, cy, m.title_w + 1.0, ch);
                if m.title_overflow {
                    // A long title thins out where it is cut: at its start only while it is moved.
                    let back = m.title_content_w + TITLE_LOOP_GAP * s - title_off;
                    r.push_side_fade(tx, cy, m.title_w, ch, title_off.min(back));
                }
                line(r, tx - title_off);
                if title_off > 0.0 {
                    line(r, tx - title_off + m.title_content_w + TITLE_LOOP_GAP * s);
                }
                if m.title_overflow {
                    r.pop_layer();
                }
                r.pop_rect_clip();
            }
        };
        let left_w_full = left_w + title_extra;

        if has_media && has_right {
            // Clean tight Dynamic Island layout: concentric album art on left, status on right, no divider!
            let content_w = left_w_full + group_gap + right_total;
            let start_x = if cw >= content_w + left_pad + 10.0 * s {
                cx + left_pad
            } else {
                (mid_x - content_w * 0.5).max(cx + 6.0 * s)
            };
            draw_media_group(
                r,
                start_x,
                art,
                is_playing,
                self.eq_phase,
            );
            draw_title(r, start_x);
            draw_right_group(r, start_x + left_w_full + group_gap);
        } else if has_media {
            let media_x = mid_x - left_w_full * 0.5;
            draw_media_group(
                r,
                media_x,
                art,
                is_playing,
                self.eq_phase,
            );
            draw_title(r, media_x);
        } else if has_right {
            draw_right_group(r, mid_x - right_total * 0.5);
        } else if !self.bar_mode {
            // (The Top Bar just stays empty when nothing plays.)
            let s_tr = i18n::tr(Lang::from_code(&self.config.language));
            r.draw_text(
                s_tr.app_name,
                cx,
                cy,
                cw,
                ch,
                family,
                13.0 * eff_fscale,
                600,
                accent,
                TextAlign::Center,
                crisp,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_volume_hud(
        &mut self,
        r: &mut NativeRenderer,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
        accent: Rgba,
        family: &str,
        fscale: f32,
        crisp: bool,
    ) {
        // Top Bar: centre on the bar, not on the capsule (taller than the bar it sits in).
        let cy = match self.bar_rect.filter(|_| self.bar_mode) {
            Some(bar) => bar.y + bar.h * 0.5 - ch * 0.5,
            None => cy,
        };
        // Top Bar: at the bar's size.
        let s = self.hud_scale();
        let fscale = fscale * s;
        let mid_y = cy + ch * 0.5;
        let btn = RectF {
            x: cx + 12.0 * s,
            y: mid_y - 14.0 * s,
            w: 28.0 * s,
            h: 28.0 * s,
        };
        let hovered = btn.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(btn.x + 14.0 * s, mid_y, 14.0 * s, hovered, false, false, accent);
        draw_volume_icon(
            r,
            btn.x + 14.0 * s,
            mid_y,
            self.volume.muted || self.volume.level == 0,
            Rgba::new(1.0, 1.0, 1.0, 0.96),
        );
        self.widgets.push(HitItem {
            rect: btn,
            action: WidgetAction::ToggleMute,
        });

        let track_x = cx + 52.0 * s;
        let track_w = (cw - 110.0 * s).max(40.0);
        let track_rect = RectF {
            x: track_x,
            y: mid_y - 10.0 * s,
            w: track_w,
            h: 20.0 * s,
        };
        let pct = if self.volume.muted {
            0.0
        } else {
            self.volume.level as f32 / 100.0
        };
        draw_slider(r, track_rect, pct, accent);
        self.widgets.push(HitItem {
            rect: track_rect,
            action: WidgetAction::DragSlider {
                id: SliderId::Volume,
                min: 0.0,
                max: 100.0,
            },
        });

        let tr = i18n::tr(Lang::from_code(&self.config.language));
        let lbl = if self.volume.muted {
            tr.mute.to_string()
        } else {
            format!("{}%", self.volume.level)
        };
        r.draw_text(
            &lbl,
            cx + cw - 62.0 * s,
            cy,
            50.0 * s,
            ch,
            family,
            12.0 * fscale,
            600,
            Rgba::new(1.0, 1.0, 1.0, 0.96),
            TextAlign::Right,
            crisp,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_system_hud(
        &mut self,
        r: &mut NativeRenderer,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
        accent: Rgba,
        family: &str,
        fscale: f32,
        crisp: bool,
    ) {
        let Some((ref kind, _)) = self.system_hud else {
            return;
        };
        let tr = i18n::tr(Lang::from_code(&self.config.language));
        // Top Bar: the HUD capsule is taller than the bar it sits in, so centre the content on
        // the bar itself instead of the (partly clipped) capsule.
        let cy = match self.bar_rect.filter(|_| self.bar_mode) {
            Some(bar) => bar.y + bar.h * 0.5 - ch * 0.5,
            None => cy,
        };
        // Top Bar: at the bar's size.
        let s = self.hud_scale();
        let fscale = fscale * s;
        let mid_y = cy + ch * 0.5;
        let icon_x = cx + 22.0 * s;

        match kind {
            SystemHudKind::Brightness(pct) => {
                // Crisp sun icon + sleek brightness bar + %
                let sun_col = Rgba::u8(250, 204, 21, 0.98);
                r.fill_circle(icon_x, mid_y, 4.2 * s, sun_col);
                for i in 0..8 {
                    let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                    r.draw_line(
                        icon_x + ang.cos() * 6.0 * s,
                        mid_y + ang.sin() * 6.0 * s,
                        icon_x + ang.cos() * 8.2 * s,
                        mid_y + ang.sin() * 8.2 * s,
                        1.4 * s,
                        sun_col,
                    );
                }
                let track = RectF {
                    x: cx + 44.0 * s,
                    y: mid_y - 10.0 * s,
                    w: (cw - 102.0 * s).max(40.0),
                    h: 20.0 * s,
                };
                draw_slider(r, track, (*pct as f32 / 100.0).clamp(0.0, 1.0), sun_col);
                r.draw_text(
                    &format!("{pct}%"),
                    cx + cw - 54.0 * s,
                    cy,
                    42.0 * s,
                    ch,
                    family,
                    12.0 * fscale,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.96),
                    TextAlign::Right,
                    crisp,
                );
            }
            SystemHudKind::CapsLock(on) | SystemHudKind::NumLock(on) => {
                let is_caps = matches!(kind, SystemHudKind::CapsLock(_));
                let col = if *on {
                    accent
                } else {
                    Rgba::new(1.0, 1.0, 1.0, 0.55)
                };
                let title = if is_caps { "Caps Lock" } else { "Num Lock" };
                let title_size = 12.5 * fscale;
                let title_w = r.measure_text_width(title, family, title_size, 600).ceil();
                // Key icon + title + ON/OFF badge laid out as one group, centred in the capsule.
                let badge_w = 40.0 * s;
                let group_w = (20.0 + 10.0 + 14.0) * s + title_w + badge_w;
                let gx = cx + ((cw - group_w) * 0.5).max(12.0 * s);
                let icon_x = gx + 10.0 * s;
                let key = (icon_x - 10.0 * s, mid_y - 9.0 * s, 20.0 * s, 18.0 * s);
                r.fill_rounded_rect(key.0, key.1, key.2, key.3, 5.0 * s, col.with_alpha(if *on { 0.25 } else { 0.12 }));
                r.draw_rounded_rect(key.0, key.1, key.2, key.3, 5.0 * s, 1.2, col.with_alpha(0.85));
                r.draw_text(
                    if is_caps { "A" } else { "1" },
                    key.0,
                    key.1,
                    key.2,
                    key.3,
                    family,
                    10.5 * fscale,
                    700,
                    col,
                    TextAlign::Center,
                    crisp,
                );
                r.draw_text(
                    title,
                    gx + 30.0 * s,
                    cy,
                    title_w + 2.0,
                    ch,
                    family,
                    title_size,
                    600,
                    Rgba::new(1.0, 1.0, 1.0, 0.96),
                    TextAlign::Left,
                    crisp,
                );
                let state_txt = if *on { "ON" } else { "OFF" };
                let badge_x = gx + 44.0 * s + title_w;
                r.fill_rounded_rect(
                    badge_x,
                    mid_y - 10.0 * s,
                    badge_w,
                    20.0 * s,
                    10.0 * s,
                    col.with_alpha(if *on { 0.28 } else { 0.12 }),
                );
                r.draw_text(
                    state_txt,
                    badge_x,
                    mid_y - 10.0 * s,
                    badge_w,
                    20.0 * s,
                    family,
                    10.5 * fscale,
                    700,
                    col,
                    TextAlign::Center,
                    crisp,
                );
            }
            SystemHudKind::DeviceConnected(name) | SystemHudKind::DeviceDisconnected(name) => {
                let connected = matches!(kind, SystemHudKind::DeviceConnected(_));
                let col = if connected {
                    Rgba::u8(52, 211, 153, 0.98)
                } else {
                    Rgba::u8(248, 113, 113, 0.95)
                };
                r.fill_circle(icon_x, mid_y, 7.5 * s, col.with_alpha(0.22));
                r.fill_circle(icon_x, mid_y, 3.6 * s, col);
                r.draw_text(
                    name,
                    cx + 38.0 * s,
                    cy,
                    (cw - 54.0 * s).max(80.0),
                    ch,
                    family,
                    12.0 * fscale,
                    600,
                    Rgba::new(1.0, 1.0, 1.0, 0.96),
                    TextAlign::Left,
                    crisp,
                );
            }
            SystemHudKind::FocusComplete => {
                let col = Rgba::u8(52, 211, 153, 0.98);
                r.fill_circle(icon_x, mid_y, 8.5 * s, col.with_alpha(0.24));
                draw_check_icon(r, icon_x, mid_y, col);
                r.draw_text(
                    tr.focus_done,
                    cx + 38.0 * s,
                    cy,
                    (cw - 52.0 * s).max(80.0),
                    ch,
                    family,
                    12.2 * fscale,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.98),
                    TextAlign::Left,
                    crisp,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_notif_banner(
        &mut self,
        r: &mut NativeRenderer,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
        family: &str,
        fscale: f32,
        base_w: u16,
        crisp: bool,
    ) {
        let Some(notif) = self.active_notif.clone() else {
            return;
        };
        let lang = Lang::from_code(&self.config.language);
        let brand_col = Rgba::from_hex(notif.accent_hex, 1.0);

        // Whole banner body is clickable to focus the notification's app/browser tab
        let open_rect = RectF {
            x: cx + 4.0,
            y: cy + 4.0,
            w: (cw - 40.0).max(40.0),
            h: (ch - 8.0).max(20.0),
        };
        self.widgets.push(HitItem {
            rect: open_rect,
            action: WidgetAction::OpenNotif,
        });

        // Brand badge squircle on left
        let icon_sz = 42.0;
        let ix = cx + 14.0;
        let iy = cy + (ch - icon_sz) * 0.5;
        r.fill_rounded_rect(ix, iy, icon_sz, icon_sz, 13.0, brand_col.with_alpha(0.92));
        r.draw_rounded_rect(
            ix,
            iy,
            icon_sz,
            icon_sz,
            13.0,
            1.0,
            Rgba::new(1.0, 1.0, 1.0, 0.30),
        );
        let badge_txt_col = if notif.accent_hex == "#E2E8F0" {
            Rgba::u8(15, 23, 42, 0.96)
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.98)
        };
        r.draw_text(
            notif.badge_text,
            ix,
            iy,
            icon_sz,
            icon_sz,
            family,
            if notif.badge_text.len() > 1 {
                13.5 * fscale
            } else {
                17.0 * fscale
            },
            700,
            badge_txt_col,
            TextAlign::Center,
            crisp,
        );

        let tx = ix + icon_sz + 12.0;
        let tw = (cw - (tx - cx) - 38.0).max(80.0);

        let now_lbl = match lang {
            Lang::Vi => "vừa xong",
            Lang::Zh => "刚刚",
            Lang::En => "now",
        };
        let header_txt = format!("{}  \u{00B7}  {}", notif.app_name.to_uppercase(), now_lbl);
        r.draw_text(
            &header_txt,
            tx,
            cy + 9.0,
            tw,
            14.0,
            family,
            10.0 * fscale,
            700,
            brand_col.with_alpha(0.95),
            TextAlign::Left,
            crisp,
        );

        let (line1, line2) = notif_text_lines(&notif, lang);

        r.draw_text(
            &line1,
            tx,
            cy + 25.0,
            tw,
            19.0,
            family,
            13.0 * fscale,
            700,
            Rgba::new(1.0, 1.0, 1.0, 0.98),
            TextAlign::Left,
            crisp,
        );
        r.draw_text(
            &line2,
            tx,
            cy + 45.0,
            tw,
            17.0,
            family,
            11.5 * fscale,
            base_w,
            Rgba::new(1.0, 1.0, 1.0, 0.74),
            TextAlign::Left,
            crisp,
        );

        // Dismiss button on right (Liquid Glass)
        let close_rect = RectF {
            x: cx + cw - 32.0,
            y: cy + (ch - 22.0) * 0.5,
            w: 22.0,
            h: 22.0,
        };
        let hov = close_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            close_rect.x + 11.0,
            close_rect.y + 11.0,
            11.0,
            hov,
            false,
            false,
            brand_col,
        );
        draw_close_icon(
            r,
            close_rect.x + 11.0,
            close_rect.y + 11.0,
            Rgba::new(1.0, 1.0, 1.0, 0.90),
        );
        self.widgets.push(HitItem {
            rect: close_rect,
            action: WidgetAction::DismissNotif,
        });
    }

    /// Top Bar: the notification as a compact chip at the right end of the bar, inside the bar.
    /// Returns the area it covers (for the dirty rect), or `None` when hidden.
/// Top Bar: YASB-style widget pills inside the bar, each its own liquid-glass pill with the
    /// bar's glass settings (preset, opacity, specular, shadow, album-art tint): CPU and RAM usage
    /// rings on the left; battery, date and time (with seconds) on the right. Every pill has a
    /// fixed width. Returns the area to present this frame (only while a pill changed).
    fn render_bar_blocks(
        &mut self,
        r: &mut NativeRenderer,
        family: &str,
        fscale: f32,
        accent: Rgba,
    ) -> Option<RectF> {
        use std::hash::{Hash, Hasher};
        let Some(bar) = self.bar_rect.filter(|_| self.bar_mode) else {
            if self.bar_block_cur.iter().any(Option::is_some) {
                self.bar_block_cur = [None; 3];
                r.set_bar_blocks([None; 3]);
            }
            self.bar_date_rect = None;
            self.bar_pills = [None; 8];
            self.bar_tray_rect = None;
            return None;
        };
        // Everything on the bar follows its size.
        let u = self.bar_size();
        let fscale = fscale * u;
        let show_clock = self.config.show_clock;
        let show_date = self.config.show_date;
        let show_secs = self.config.clock_seconds;
        let lang = Lang::from_code(&self.config.language);
        let show_bat = self.config.show_battery && self.stats.has_battery;
        let show_sys = self.config.show_sys_stats;
        let is24 = self.config.clock_24h;

        // One step bolder than the chosen weight: small text on glass
        let fw = self.config.font_weight.clamp(400, 700) + 100;
        let lw_b = (fw + 100).min(800);
        let t_sz = 13.0 * fscale;
        let d_sz = 12.5 * fscale;
        let b_sz = 12.0 * fscale;
        let l_sz = 10.5 * fscale;
        let v_sz = 12.0 * fscale;

        let fix_sig = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            family.hash(&mut h);
            (fscale.to_bits(), fw).hash(&mut h);
            self.config.language.hash(&mut h);
            (is24, show_secs, &self.config.date_format).hash(&mut h);
            h.finish()
        };
        if self.bar_fixed.0 != fix_sig || fix_sig == 0 {
            let mut buf = [0u8; 4];
            let digit_w = ('0'..='9')
                .map(|c| r.measure_text_width(c.encode_utf8(&mut buf), family, t_sz, fw))
                .fold(0.0f32, f32::max);
            let colon_w = r.measure_text_width(":", family, t_sz, fw);
            let suffix_w = if is24 {
                0.0
            } else {
                r.measure_text_width(" AM", family, t_sz, fw)
                    .max(r.measure_text_width(" PM", family, t_sz, fw))
            };
            let mut date_w = 0.0f32;
            for n in 0..10u16 {
                // Every digit in every place, with each weekday name when the format has one.
                let (two, four) = (n * 11, n * 1111);
                for wd in 0..7 {
                    let d = bar_date_text(&self.config.date_format, lang, wd, two, two, four);
                    date_w = date_w.max(r.measure_text_width(&d, family, d_sz, fw));
                }
            }
            let fixed = BarFixedW {
                digit_w,
                colon_w,
                time_w: if show_secs {
                    digit_w * 6.0 + colon_w * 2.0 + suffix_w
                } else {
                    digit_w * 4.0 + colon_w + suffix_w
                },
                date_w,
                pct_w: r.measure_text_width("100%", family, b_sz, fw),
                lbl_w: r
                    .measure_text_width("CPU", family, l_sz, lw_b)
                    .max(r.measure_text_width("RAM", family, l_sz, lw_b))
                    .max(r.measure_text_width("GPU", family, l_sz, lw_b)),
                val_w: r.measure_text_width("100%", family, v_sz, fw),
            };
            self.bar_fixed = (fix_sig, fixed);
        }
        let f = self.bar_fixed.1;

        // Layout (canvas DIPs): pills are as tall as the notification chip, centered in the bar.
        let h = bar.h - 8.0 * u;
        let y = bar.y + (bar.h - h) * 0.5;
        let pad = 12.0 * u;
        let gap = 6.0 * u;
        let ring_d = 20.0 * u;
        let bat_icon_adv = 25.0 * u;

        // The look: one long bubble, or a glass block per group ("split" with the gap above it,
        // "flush" and "soft" against the screen's edges).
        let look = self.config.bar_style.as_str();
        let split = look != "one";
        let against = matches!(look, "flush" | "soft");
        let screen = self.bar_edges.unwrap_or(bar);
        let (outer_l, outer_r) = if against { (screen.x, screen.x + screen.w) } else { (bar.x, bar.x + bar.w) };
        // Room between a block's side and the pill next to it.
        let inset = if split { BAR_BLOCK_INSET * u } else { (bar.h - h) * 0.5 };
        let (left0, right0) = (outer_l + inset, outer_r - inset);

        // The Island stays in the middle of the one long bubble; in a block it may be a group's.
        let groups = self.bar_groups_shown();
        let side_of = |i: usize| (0..3).find(|&s| groups[s].contains(&i)).unwrap_or(2);
        let music_side = side_of(P_MUSIC);
        // The Island's widest in a block: it is as wide as what plays needs, up to that.
        let music_max = if look == "soft" { BAR_MUSIC_W_SOFT } else { BAR_MUSIC_W } * u;
        let music_w = self.bar_music_w(music_max);

        // A narrow screen (or a lot of pills): leave out the least important ones, in this order,
        // until the Island in the middle has its room.
        let island_min_w = 240.0 * u;
        let island_least_w = 180.0 * u;
        let island_gap = BAR_ISLAND_GAP * u;
        let island_cx = CANVAS_W * 0.5;
        let (half_min, half_least) = if split {
            (music_w * 0.5, music_w * 0.5)
        } else {
            (island_min_w * 0.5, island_least_w * 0.5)
        };

        // Recycle Bin pill (hover = popup, click = open)
        let bin_n = self.bar_data.bin_items;
        let bin_txt = if bin_n > 999 { "999+".to_string() } else { bin_n.to_string() };
        let bin_tw = r.measure_text_width(&bin_txt, family, b_sz, fw);
        let bin_pw = (pad * 2.0 + 18.0 * u + bin_tw).ceil();
        // Keyboard input language (Windows' "ENG")
        let kbd_txt = self
            .kbd_layouts
            .iter()
            .find(|k| k.id == self.kbd_current)
            .or(self.kbd_layouts.first())
            .filter(|_| self.config.show_kbd_lang)
            .map(|k| k.abbr.clone());
        let kbd_tw = kbd_txt
            .as_deref()
            .map_or(0.0, |s| r.measure_text_width(s, family, b_sz, fw));
        let kbd_pw = (pad * 2.0 + kbd_tw).ceil();
        let time_pw = (f.time_w + pad * 2.0).ceil();
        let date_pw = (f.date_w + pad * 2.0).ceil();
        let bat_pw = (bat_icon_adv + f.pct_w + pad * 2.0 - 2.0 * u).ceil();
        // Wi-Fi and Bluetooth pills (a click opens their popup)
        let wifi_on = self.bar_data.has_wifi && self.config.show_wifi;
        let ssid_txt = self.bar_data.wifi_ssid.as_deref().map(|s| ellipsize_chars(s, 14));
        let mut wifi_tw = ssid_txt
            .as_deref()
            .map_or(0.0, |s| r.measure_text_width(s, family, b_sz, fw));
        let wifi_w = |tw: f32| (pad * 2.0 + 16.0 * u + if tw > 0.0 { 6.0 * u + tw } else { 0.0 }).ceil();
        let wifi_bars_n = if ssid_txt.is_some() { wifi_bars(self.bar_data.wifi_signal) } else { 0 };
        let bt_on = self.bar_data.bt_radio_on.filter(|_| self.config.show_bluetooth);
        let bt_n = self.bar_data.bt_devices.len();
        let bt_txt = (bt_n > 0).then(|| bt_n.to_string());
        let bt_tw = bt_txt
            .as_deref()
            .map_or(0.0, |s| r.measure_text_width(s, family, b_sz, fw));
        let bt_pw = (pad * 2.0 + 8.0 * u + if bt_tw > 0.0 { 6.0 * u + bt_tw } else { 0.0 }).ceil();
        // Windows hidden-icons (tray) button
        let tray_pw = h;
        let sys_pw = (pad * 2.0 + ring_d + 10.0 * u + f.lbl_w + f.val_w).ceil();
        // Camera / microphone dots
        let dots = self.config.show_privacy_dots;
        let (cam_on, mic_on) = (dots && self.stats.camera_active, dots && self.stats.mic_active);
        let dots_pw = if cam_on && mic_on { h + 13.0 * u } else { h };

        // A newer version (as wide at 9 % as at 100 %)
        let update = self.update_offer().cloned();
        let update_txt = update.as_ref().map_or(String::new(), |o| update_label(lang, o));
        let update_tw = match &update {
            Some(o) if matches!(o.step, Step::Comes(_)) => {
                let widest = Offer { step: Step::Comes(100), ..o.clone() };
                r.measure_text_width(&update_label(lang, &widest), family, b_sz, lw_b)
            }
            Some(_) => r.measure_text_width(&update_txt, family, b_sz, lw_b),
            None => 0.0,
        };
        let update_pw = (pad * 2.0 + 18.0 * u + update_tw).ceil();

        const N: usize = BAR_PILLS.len();
        let mut show = [false; N];
        let mut pw = [0.0f32; N];
        for (i, on, w) in [
            (P_TRAY, self.config.show_tray, tray_pw),
            (P_BT, bt_on.is_some(), bt_pw),
            (P_WIFI, wifi_on, wifi_w(wifi_tw)),
            (P_BAT, show_bat, bat_pw),
            (P_DATE, show_date, date_pw),
            (P_CLOCK, show_clock, time_pw),
            (P_KBD, kbd_txt.is_some(), kbd_pw),
            (P_BIN, self.config.show_recycle_bin, bin_pw),
            (P_RAM, show_sys, sys_pw),
            (P_CPU, show_sys, sys_pw),
            (P_GPU, show_sys, sys_pw),
            (P_DOTS, cam_on || mic_on, dots_pw),
            (P_MUSIC, music_side != 1, music_w),
            (P_UPDATE, update.is_some(), update_pw),
        ] {
            show[i] = on;
            pw[i] = w;
        }
        // A group's pills (the title aside: it makes room), each with the gap after it.
        let used = |side: usize, show: &[bool; N], pw: &[f32; N]| -> f32 {
            groups[side].iter().filter(|&&i| show[i] && i != P_TITLE).map(|&i| pw[i] + gap).sum()
        };
        // What each side is short of, the Island in the middle keeping `half` of its width (or,
        // with the Island in a group, the two groups side by side).
        let short = |half: f32, show: &[bool; N], pw: &[f32; N]| -> [f32; 3] {
            let (l, rr) = (used(0, show, pw), used(2, show, pw));
            if music_side == 1 {
                let left = left0 + l - gap - (island_cx - half - island_gap);
                let right = island_cx + half + island_gap - (right0 - rr + gap);
                [left, 0.0, right]
            } else {
                let both = left0 + l + rr - gap * 2.0 + island_gap - right0;
                [both, 0.0, both]
            }
        };
        if show[P_WIFI] && wifi_tw > 0.0 && short(half_min, &show, &pw)[side_of(P_WIFI)] > 0.0 {
            wifi_tw = 0.0;
            pw[P_WIFI] = wifi_w(0.0);
        }
        for i in [P_KBD, P_BIN, P_DATE, P_GPU, P_CPU] {
            if show[i] && short(half_min, &show, &pw)[side_of(i)] > 0.0 {
                show[i] = false;
            }
        }
        // Bluetooth only when even the narrowest Island would not fit.
        if show[P_BT] && short(half_least, &show, &pw)[side_of(P_BT)] > 0.0 {
            show[P_BT] = false;
        }
        let bt_on = bt_on.filter(|_| show[P_BT]);
        let wifi_pw = pw[P_WIFI];
        let ssid_txt = ssid_txt.filter(|_| wifi_tw > 0.0);

        // The window in front: app icon + title, in what room the pills leave it, ending well
        // before the Island (long titles end in "…").
        let title_side = side_of(P_TITLE);
        let island_l = self.bar_island_left.unwrap_or(island_cx - half_min);
        let free = match (music_side, title_side) {
            (1, 0) => island_l - 24.0 * u - (left0 + used(0, &show, &pw)),
            (1, _) => right0 - used(2, &show, &pw) - (island_cx * 2.0 - island_l + 24.0 * u),
            _ => right0 - left0 - used(0, &show, &pw) - used(2, &show, &pw) - 24.0 * u,
        };
        let title_max = (free - 8.0 * u).min(156.0 * fscale).floor();
        let act = self
            .active_win
            .as_ref()
            .filter(|_| title_max > 90.0 * u && self.config.show_active_window)
            .map(|a| (a.title.clone(), a.app.clone()));
        if let Some((_, app)) = &act {
            if self.active_icon.as_ref().map(|(k, _)| k) != Some(app) {
                let d = self
                    .active_win
                    .as_ref()
                    .and_then(|a| a.icon.as_ref())
                    .and_then(|b| r.decode_art(b));
                self.active_icon = Some((app.clone(), d));
            }
        }
        let act_icon = act.is_some() && matches!(self.active_icon, Some((_, Some(_))));
        let icon_adv = if act_icon { 23.0 * u } else { 0.0 };
        let act_tw = act.as_ref().map_or(0.0, |(t, _)| {
            (r.measure_text_width(t, family, b_sz, fw) + 4.0).min(title_max - icon_adv)
        });
        show[P_TITLE] = act.is_some();
        pw[P_TITLE] = 8.0 * u + icon_adv + act_tw;

        // Placed in the user's order: the left group from the left, the right one from the right.
        let mut at: [Option<f32>; N] = [None; N];
        let mut left_end = left0;
        for &i in groups[0].iter().filter(|&&i| show[i]) {
            at[i] = Some(left_end);
            left_end += pw[i] + gap;
        }
        let left_end = left_end - gap;
        let mut right_start = right0;
        for &i in groups[2].iter().rev().filter(|&&i| show[i]) {
            right_start -= pw[i];
            at[i] = Some(right_start);
            right_start -= gap;
        }
        let right_start = right_start + gap;
        let any_left = left_end > left0;
        let any_right = right_start < right0;
        let [tray_x, bt_x, wifi_x, bat_x, date_x, time_x, kbd_x, bin_x, ram_x, cpu_x, gpu_x, dots_x, title_at, music_x, update_x] = at;

        // The Island: its room in the middle (the title gives way to it), or its place in a group.
        let (cx, room) = match music_x {
            Some(x) => (x + music_w * 0.5, music_w),
            None => {
                let gives = |s: usize| if show[P_TITLE] && title_side == s { pw[P_TITLE] + gap } else { 0.0 };
                let half = (right_start + gives(2) - island_cx).min(island_cx - (left_end - gives(0))) - island_gap;
                let room = (half * 2.0).floor().clamp(island_least_w, CANVAS_W - 24.0);
                (island_cx, if split { room.min(music_max) } else { room })
            }
        };
        // Settings open (the Island it is drawn in) stays where it is while the music pill is
        // dragged elsewhere; it goes there once Settings closes.
        let island_at = if self.settings_open { self.bar_island_cx } else { cx };
        if room != self.bar_island_room || island_at != self.bar_island_cx {
            // The Island takes its new place and width in the next frame.
            self.bar_island_room = room;
            self.bar_island_cx = island_at;
            self.draw_again = true;
        }

        // The glass blocks, each sliding to its new length.
        let mut want: [Option<BarBlock>; 3] = if split {
            let top = if against { screen.y } else { bar.y };
            let radius = if look == "soft" { BAR_SOFT_RADIUS * u } else { bar.h * 0.5 };
            let block = |x0: f32, x1: f32, edge_l: bool, edge_r: bool| BarBlock {
                x: x0,
                y: top,
                w: x1 - x0,
                h: bar.y + bar.h - top,
                r: radius,
                edge_l,
                edge_r,
                edge_top: against,
                soft: look == "soft",
                unit: u,
            };
            [
                any_left.then(|| block(outer_l, left_end + inset, against, false)),
                (music_side == 1).then(|| {
                    // A volume / system HUD in it: as wide as the HUD.
                    let hud = self.show_vol_hud() || self.show_system_hud();
                    let w = if hud { self.target_size().0 } else { self.bar_music_w(room) };
                    block(cx - w * 0.5, cx + w * 0.5, false, false)
                }),
                any_right.then(|| block(right_start - inset, outer_r, false, against)),
            ]
        } else {
            [None; 3]
        };
        let now_t = Instant::now();
        let dt = self.bar_block_at.map_or(0.0, |t| now_t.duration_since(t).as_secs_f32()).min(0.05);
        self.bar_block_at = Some(now_t);
        let k = self.block_step(dt);
        self.bar_middle = want[1];
        want[1] = want[1].map(|own| self.middle_block(own));
        let mut cur = self.bar_block_cur;
        let mut sliding = false;
        for (i, (c, w)) in cur.iter_mut().zip(want).enumerate() {
            *c = match (*c, w) {
                // The middle block follows the Island as it opens, frame by frame.
                _ if i == 1 && self.island_out => w,
                (Some(old), Some(w)) if old.y == w.y && old.r == w.r => {
                    let step = |a: f32, b: f32| if (b - a).abs() < 0.3 { b } else { a + (b - a) * k };
                    let (x0, x1) = (step(old.x, w.x), step(old.x + old.w, w.x + w.w));
                    sliding |= x0 != w.x || x1 != w.x + w.w;
                    Some(BarBlock { x: x0, w: x1 - x0, ..w })
                }
                _ => w,
            };
        }
        let strip = RectF { x: screen.x, y: screen.y, w: screen.w, h: bar.y + bar.h - screen.y };
        if let Some(moved) = blocks_moved_area(&self.bar_block_cur, &cur, strip) {
            // Drawn in the next frame.
            self.set_blocks(r, cur, moved);
            self.draw_again = true;
        }
        if sliding {
            self.draw_again = true;
        } else {
            self.bar_block_at = None;
        }

        let title_x = title_at.map_or(0.0, |x| x + 8.0 * u);
        let act_text_x = title_x + icon_adv;

        let now = local_time_parts();
        let time_str = format_bar_time(now, is24, show_secs);
        let date_str = bar_date_text(&self.config.date_format, lang, now.3, now.2, now.1, now.0);
        let cpu = self.stats.cpu_percent.min(100);
        let ram = self.stats.ram_percent.min(100);
        let gpu = self.bar_data.gpu.map_or(0, |g| g.round() as u8).min(100);

        // Area covered by each group (plus their soft shadow).
        let span = |x0: f32, x1: f32| RectF {
            x: x0 - 4.0 * u,
            y: bar.y,
            w: x1 - x0 + 8.0 * u,
            h: bar.h,
        };
        let group_area = [
            any_left.then(|| span(left0, left_end)),
            any_right.then(|| span(right_start, right0)),
            title_at.map(|x| span(x, x + 8.0 * u + title_max.max(icon_adv + act_tw))),
        ];

        // The notification chip slides in over the right-side pills: fade the covered ones out.
        let cover = if self.notif_chip_t > 0.001 {
            self.notif_chip_rect
                .filter(|c| c.y < bar.y + bar.h)
                .map(|c| (c.x, c.x + c.w, self.notif_chip_t))
        } else {
            None
        };
        // So does the Island where it is wider than its room (opened, narrow screen).
        let cap = self.capsule_rect;
        let fade = |px: f32, pw: f32| -> f32 {
            let chip = match cover {
                Some((l, rr, t)) if px + pw > l && px < rr => 1.0 - t,
                _ => 1.0,
            };
            let over = (px + pw).min(cap.x + cap.w) - px.max(cap.x);
            chip * (1.0 - over / 16.0).clamp(0.0, 1.0)
        };
        let act_a = fade(title_x, icon_adv + act_tw);
        let alpha = |x: Option<f32>, w: f32| x.map_or(1.0, |x| fade(x, w));
        let bat_a = alpha(bat_x, bat_pw);
        let date_a = alpha(date_x, date_pw);
        let time_a = alpha(time_x, time_pw);
        let bin_a = alpha(bin_x, bin_pw);
        let kbd_a = alpha(kbd_x, kbd_pw);
        let wifi_a = alpha(wifi_x, wifi_pw);
        let bt_a = alpha(bt_x, bt_pw);
        let tray_a = alpha(tray_x, tray_pw);
        let sys_a = [alpha(ram_x, sys_pw), alpha(cpu_x, sys_pw), alpha(gpu_x, sys_pw)];
        let dots_a = alpha(dots_x, dots_pw);
        let update_a = alpha(update_x, update_pw);

        // What each group shows (with the layout they all share), so a change repaints only
        // the group it is in: a new CPU % or window title is not a full-width repaint.
        let sig = {
            let mut hs = [(); 3].map(|_| std::collections::hash_map::DefaultHasher::new());
            for h in &mut hs {
                fix_sig.hash(h);
                (r.ink(Rgba::new(1.0, 1.0, 1.0, 1.0)).rgb_key(), self.ctrl_passthrough, r.text_edge).hash(h);
                for v in [bar.x, bar.y, bar.w, bar.h] {
                    v.to_bits().hash(h);
                }
                for x in at {
                    x.map(f32::to_bits).hash(h);
                }
            }
            let pct = |a: f32| (a * 100.0).round() as i32;
            for (i, side) in [0, 2].into_iter().enumerate() {
                let h = &mut hs[i];
                for &p in groups[side].iter().filter(|&&p| show[p]) {
                    p.hash(h);
                    match p {
                        P_TRAY => pct(tray_a).hash(h),
                        P_BT => (pct(bt_a), bt_on, bt_n).hash(h),
                        P_WIFI => (pct(wifi_a), &ssid_txt, wifi_bars_n, wifi_tw.to_bits()).hash(h),
                        P_BAT => {
                            pct(bat_a).hash(h);
                            let s = &self.stats;
                            (s.battery_percent, s.is_charging, s.battery_held, s.energy_saver).hash(h);
                        }
                        P_DATE => (pct(date_a), &date_str).hash(h),
                        P_CLOCK => (pct(time_a), &time_str).hash(h),
                        P_KBD => (pct(kbd_a), &kbd_txt).hash(h),
                        P_BIN => (pct(bin_a), &bin_txt).hash(h),
                        P_RAM | P_CPU | P_GPU => {
                            (sys_a.map(pct), cpu, ram, gpu).hash(h);
                            self.config.accent_color.hash(h);
                        }
                        P_DOTS => (pct(dots_a), cam_on, mic_on).hash(h),
                        P_UPDATE => {
                            (pct(update_a), &update_txt).hash(h);
                            self.config.accent_color.hash(h);
                        }
                        _ => {}
                    }
                }
            }
            (&act, act_icon, title_max as i32, pct(act_a)).hash(&mut hs[2]);
            hs.map(|h| h.finish())
        };
        for i in 0..3 {
            if sig[i] != self.bar_blocks_sig[i] || group_area[i] != self.bar_group_area[i] {
                // Repaint the group's old + new area.
                self.bar_blocks_sig[i] = sig[i];
                for area in [self.bar_group_area[i], group_area[i]].into_iter().flatten() {
                    self.bar_repaint.add(area);
                }
                self.bar_group_area[i] = group_area[i];
            }
        }
        let rect_at = |x: Option<f32>, w: f32, a: f32| x.filter(|_| a > 0.5).map(|x| RectF { x, y, w, h });
        self.bar_date_rect = rect_at(date_x, date_pw, date_a);
        // RAM / CPU / GPU pills open Task Manager; their popup grows out of those beside the first.
        let sys_rects = [ram_x, cpu_x, gpu_x].map(|x| rect_at(x, sys_pw, 1.0));
        self.bar_sys_rects = sys_rects;
        let sys_side = [P_RAM, P_CPU, P_GPU].into_iter().find(|&p| show[p]).map(side_of);
        self.bar_sys_rect = [P_RAM, P_CPU, P_GPU]
            .into_iter()
            .zip(sys_rects)
            .filter(|&(p, _)| Some(side_of(p)) == sys_side)
            .filter_map(|(_, r)| r)
            .reduce(union_rectf);
        // Popups that open on hover leave the click for the pill's own action; without hover the
        // click opens them.
        let hover_opens = BarPop::ALL.map(|k| self.hover_opens(k.key()));
        let date_hover = self.hover_opens("date");
        let pill_action = |k: BarPop, click: WidgetAction| {
            if hover_opens[k.idx()] {
                click
            } else {
                WidgetAction::BarPopToggle(k)
            }
        };
        for rect in sys_rects.into_iter().flatten() {
            self.widgets.push(HitItem {
                rect: self.bar_reach(rect),
                action: pill_action(BarPop::SysMon, WidgetAction::OpenTaskManager),
            });
        }
        let bin_rect = rect_at(bin_x, bin_pw, bin_a);
        let wifi_rect = rect_at(wifi_x, wifi_pw, wifi_a);
        let bt_rect = rect_at(bt_x, bt_pw, bt_a);
        self.bar_tray_rect = rect_at(tray_x, tray_pw, tray_a);
        let kbd_rect = rect_at(kbd_x, kbd_pw, kbd_a);
        let dots_rect = rect_at(dots_x, dots_pw, dots_a);
        let update_rect = rect_at(update_x, update_pw, update_a);
        let update_asks = update.as_ref().is_some_and(|o| matches!(o.step, Step::Waits | Step::Failed));
        self.bar_pills = [bin_rect, kbd_rect, bt_rect, wifi_rect, self.bar_sys_rect, self.bar_tray_rect, dots_rect, update_rect];
        let hits = [
            (bin_rect, pill_action(BarPop::Trash, WidgetAction::OpenRecycleBin)),
            (self.bar_date_rect.filter(|_| !date_hover), WidgetAction::CalToggle),
            (kbd_rect, pill_action(BarPop::Kbd, WidgetAction::KbdNext)),
            (wifi_rect, WidgetAction::BarPopToggle(BarPop::Wifi)),
            (bt_rect, WidgetAction::BarPopToggle(BarPop::Bluetooth)),
            (self.bar_tray_rect, WidgetAction::BarPopToggle(BarPop::Tray)),
            (dots_rect, WidgetAction::BarPopToggle(BarPop::Privacy)),
            (update_rect.filter(|_| update_asks), WidgetAction::BarPopToggle(BarPop::Update)),
        ];
        for (rect, action) in hits {
            if let Some(rect) = rect {
                let rect = self.bar_reach(rect);
                self.widgets.push(HitItem { rect, action });
            }
        }

        if r.push_bar_clip() {
            if self.ctrl_passthrough {
                r.push_opacity_layer_in(0.42, (bar.x, bar.y, bar.w, bar.h));
            }
            let art_op = if self.config.ambient_glow && self.media.has_session {
                0.34
            } else {
                0.0
            };
            let art = if art_op > 0.0 { self.art.as_ref() } else { None };
            // A bright album art tints the pills light: darken them in step so the white
            // numbers stay readable (dark art leaves the pills unchanged).
            // A light veil on bright art (its colours stay recognisable) + a soft text shadow.
            let luma = art.map_or(0.0, |a| a.luma);
            let scrim = ((luma - 0.30) / 0.55).clamp(0.0, 1.0) * 0.24;
            let pill = |r: &mut NativeRenderer, x: f32, w: f32| {
                r.draw_bar_block(x, y, w, h, art, art_op);
                if scrim > 0.005 {
                    r.fill_rounded_rect(x, y, w, h, h * 0.5, Rgba::new(0.0, 0.0, 0.0, scrim));
                }
            };
            let white = Rgba::new(1.0, 1.0, 1.0, 0.96);
            let mid_y = y + h * 0.5;

            let sys = [(ram_x, "RAM", ram), (cpu_x, "CPU", cpu), (gpu_x, "GPU", gpu)];
            for (i, (x, label, pct)) in sys.into_iter().enumerate() {
                let Some(x) = x.filter(|_| sys_a[i] > 0.01) else {
                    continue;
                };
                if sys_a[i] < 0.995 {
                    r.push_opacity_layer_in(sys_a[i], (x - 12.0 * u, y - 8.0 * u, sys_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, sys_pw);
                let ring_col = if pct >= 90 {
                    Rgba::u8(248, 113, 113, 0.98)
                } else if pct >= 70 {
                    Rgba::u8(251, 191, 36, 0.98)
                } else {
                    accent.with_alpha(0.98)
                };
                // Content centered in the fixed-width pill (by its real width).
                let val = format!("{pct}%");
                let lw = r.measure_text_width(label, family, l_sz, lw_b);
                let vw = r.measure_text_width(&val, family, v_sz, fw);
                let content_w = ring_d + 12.0 * u + lw + vw;
                let cx0 = x + ((sys_pw - content_w) * 0.5).max(0.0);
                let rcx = cx0 + ring_d * 0.5;
                draw_usage_ring(r, rcx, mid_y, ring_d * 0.5 - 1.5 * u, 2.6 * u, pct as f32 / 100.0, ring_col);
                let lx = cx0 + ring_d + 7.0 * u;
                draw_pill_text(
                r,
                    label,
                    lx,
                    y,
                    f.lbl_w + 4.0,
                    h,
                    family,
                    l_sz,
                    lw_b,
                    Rgba::new(1.0, 1.0, 1.0, 0.62),
                    TextAlign::Left,
                );
                draw_pill_text(
                r,
                    &val,
                    lx + lw + 5.0 * u,
                    y,
                    f.val_w + 4.0,
                    h,
                    family,
                    v_sz,
                    fw,
                    white,
                    TextAlign::Left,
                );
                if sys_a[i] < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = dots_x.filter(|_| dots_a > 0.01) {
                if dots_a < 0.995 {
                    r.push_opacity_layer_in(dots_a, (x - 12.0 * u, y - 8.0 * u, dots_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, dots_pw);
                let green = cam_on.then_some(Rgba::u8(34, 197, 94, 1.0));
                let orange = mic_on.then_some(Rgba::u8(251, 146, 60, 1.0));
                for (i, col) in [green, orange].into_iter().flatten().enumerate() {
                    let dx = x + h * 0.5 + i as f32 * 13.0 * u;
                    r.fill_circle(dx, mid_y, 6.0 * u, col.with_alpha(0.28));
                    r.fill_circle(dx, mid_y, 3.6 * u, col);
                }
                if dots_a < 0.995 {
                    r.pop_layer();
                }
            }
            // Active window title
            if let Some((t, _)) = act.as_ref().filter(|_| act_a > 0.01) {
                if act_a < 0.995 {
                    r.push_opacity_layer_in(act_a, (title_x - 2.0, y, act_text_x - title_x + act_tw + 4.0, h));
                }
                if act_icon {
                    if let Some((_, Some(art))) = &self.active_icon {
                        let k = r.px_scale();
                        let ix = (title_x * k).round() / k;
                        let iy = ((mid_y - 8.0 * u) * k).round() / k;
                        r.draw_art_cover(art, ix, iy, 16.0 * u, 16.0 * u, 0.0);
                    }
                }
                draw_pill_text(
                    r,
                    t,
                    act_text_x,
                    y,
                    act_tw.max(10.0),
                    h,
                    family,
                    b_sz,
                    fw,
                    Rgba::new(1.0, 1.0, 1.0, 0.92),
                    TextAlign::Left,
                );
                if act_a < 0.995 {
                    r.pop_layer();
                }
            }
            // Tray button: chevron down
            if let Some(tray_x) = tray_x.filter(|_| tray_a > 0.01) {
                if tray_a < 0.995 {
                    r.push_opacity_layer_in(tray_a, (tray_x - 12.0 * u, y - 8.0 * u, tray_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, tray_x, tray_pw);
                let cx = tray_x + tray_pw * 0.5;
                let col = r.ink(Rgba::new(1.0, 1.0, 1.0, 0.92));
                let chevron = [(cx - 4.5 * u, mid_y - 2.0 * u), (cx, mid_y + 2.5 * u), (cx + 4.5 * u, mid_y - 2.0 * u)];
                r.draw_with_glow(col, |r| r.draw_polyline(&chevron, 1.8 * u, col));
                if tray_a < 0.995 {
                    r.pop_layer();
                }
            }
            // A newer version: the only pill filled with a colour
            if let (Some(x), Some(o)) = (update_x.filter(|_| update_a > 0.01), &update) {
                if update_a < 0.995 {
                    r.push_opacity_layer_in(update_a, (x - 12.0 * u, y - 8.0 * u, update_pw + 24.0 * u, h + 26.0 * u));
                }
                let dim = |k: f32| Rgba::new(accent.r * k, accent.g * k, accent.b * k, 1.0);
                let (fill, ink) = match o.step {
                    Step::Waits => (accent.with_alpha(1.0), ink_on(accent)),
                    Step::Failed => (AMBER, ink_on(AMBER)),
                    Step::Comes(_) | Step::Opens => (dim(0.40), Rgba::new(0.97, 0.97, 0.97, 1.0)),
                };
                r.fill_rounded_rect(x, y, update_pw, h, h * 0.5, fill);
                let done = match o.step {
                    Step::Comes(percent) => percent as f32 / 100.0,
                    Step::Opens => 1.0,
                    _ => 0.0,
                };
                if done > 0.0 {
                    r.push_rect_clip(x, y, update_pw * done, h);
                    r.fill_rounded_rect(x, y, update_pw, h, h * 0.5, dim(0.62));
                    r.pop_rect_clip();
                }
                r.draw_rounded_rect(x + 0.5, y + 0.5, update_pw - 1.0, h - 1.0, h * 0.5 - 0.5, 1.0, Rgba::new(0.97, 0.97, 0.97, 0.55));
                let cx0 = x + pad;
                if o.step == Step::Failed {
                    draw_alert_icon(r, cx0 + 6.0 * u, mid_y, u, ink);
                } else {
                    draw_update_icon(r, cx0 + 6.0 * u, mid_y, u, ink);
                }
                draw_pill_text(r, &update_txt, cx0 + 18.0 * u, y, update_tw + 4.0, h, family, b_sz, lw_b, ink, TextAlign::Left);
                if update_a < 0.995 {
                    r.pop_layer();
                }
            }
            // Recycle Bin
            if let Some(bin_x) = bin_x.filter(|_| bin_a > 0.01) {
                if bin_a < 0.995 {
                    r.push_opacity_layer_in(bin_a, (bin_x - 12.0 * u, y - 8.0 * u, bin_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, bin_x, bin_pw);
                let cx0 = bin_x + ((bin_pw - (20.0 * u + bin_tw)) * 0.5).max(0.0);
                let ink = Rgba::new(1.0, 1.0, 1.0, 0.92);
                r.draw_with_glow(white, |r| draw_trash_icon(r, cx0 + 7.0 * u, mid_y, u, ink));
                draw_pill_text(r, &bin_txt, cx0 + 20.0 * u, y, bin_tw + 4.0, h, family, b_sz, fw, white, TextAlign::Left);
                if bin_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let (Some(x), Some(t)) = (kbd_x.filter(|_| kbd_a > 0.01), kbd_txt.as_deref()) {
                if kbd_a < 0.995 {
                    r.push_opacity_layer_in(kbd_a, (x - 12.0 * u, y - 8.0 * u, kbd_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, kbd_pw);
                draw_pill_text(r, t, x, y, kbd_pw, h, family, b_sz, fw, white, TextAlign::Center);
                if kbd_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = bt_x.filter(|_| bt_a > 0.01) {
                if bt_a < 0.995 {
                    r.push_opacity_layer_in(bt_a, (x - 12.0 * u, y - 8.0 * u, bt_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, bt_pw);
                let cx0 = x + ((bt_pw - (10.0 * u + if bt_tw > 0.0 { 6.0 * u + bt_tw } else { 0.0 })) * 0.5).max(0.0);
                let icol = if bt_on == Some(true) {
                    Rgba::new(1.0, 1.0, 1.0, 0.95)
                } else {
                    Rgba::new(1.0, 1.0, 1.0, 0.40)
                };
                r.draw_with_glow(icol, |r| draw_bt_icon(r, cx0 + 5.0 * u, mid_y, 0.85 * u, icol));
                if let Some(t) = bt_txt.as_deref() {
                    draw_pill_text(r, t, cx0 + 16.0 * u, y, bt_tw + 4.0, h, family, b_sz, fw, white, TextAlign::Left);
                }
                if bt_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = wifi_x.filter(|_| wifi_a > 0.01) {
                if wifi_a < 0.995 {
                    r.push_opacity_layer_in(wifi_a, (x - 12.0 * u, y - 8.0 * u, wifi_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, wifi_pw);
                let cx0 = x + ((wifi_pw - (18.0 * u + if wifi_tw > 0.0 { 6.0 * u + wifi_tw } else { 0.0 })) * 0.5).max(0.0);
                let off = Rgba::new(1.0, 1.0, 1.0, 0.28);
                r.draw_with_glow(white, |r| {
                    draw_wifi_icon(r, cx0 + 9.0 * u, mid_y + 6.3 * u, 0.85 * u, wifi_bars_n, white.with_alpha(0.95), off);
                });
                if let Some(t) = ssid_txt.as_deref() {
                    draw_pill_text(r, t, cx0 + 24.0 * u, y, wifi_tw + 4.0, h, family, b_sz, fw, white, TextAlign::Left);
                }
                if wifi_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = bat_x.filter(|_| bat_a > 0.01) {
                if bat_a < 0.995 {
                    r.push_opacity_layer_in(bat_a, (x - 12.0 * u, y - 8.0 * u, bat_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, bat_pw);
                let pct = self.stats.battery_percent;
                let bat = Battery::of(&self.stats);
                // Icon (18 + terminal nub) + gap + text, centered in the fixed-width pill.
                let txt = format!("{pct}%");
                let tw = r.measure_text_width(&txt, family, b_sz, fw);
                let icon_w = 20.0 * u;
                let ix = x + ((bat_pw - (icon_w + 5.0 * u + tw)) * 0.5).max(0.0);
                let col = bat.color();
                r.draw_with_glow(col, |r| draw_battery_icon(r, ix, mid_y, u, bat));
                draw_pill_text(
                    r,
                    &txt,
                    ix + icon_w + 5.0 * u,
                    y,
                    f.pct_w + 4.0,
                    h,
                    family,
                    b_sz,
                    fw,
                    col,
                    TextAlign::Left,
                );
                if bat_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = date_x.filter(|_| date_a > 0.01) {
                if date_a < 0.995 {
                    r.push_opacity_layer_in(date_a, (x - 12.0 * u, y - 8.0 * u, date_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, date_pw);
                draw_pill_text(
                    r,
                    &date_str,
                    x,
                    y,
                    date_pw,
                    h,
                    family,
                    d_sz,
                    fw,
                    Rgba::new(1.0, 1.0, 1.0, 0.92),
                    TextAlign::Center,
                );
                if date_a < 0.995 {
                    r.pop_layer();
                }
            }
            if let Some(x) = time_x.filter(|_| time_a > 0.01) {
                if time_a < 0.995 {
                    r.push_opacity_layer_in(time_a, (x - 12.0 * u, y - 8.0 * u, time_pw + 24.0 * u, h + 26.0 * u));
                }
                pill(r, x, time_pw);
                draw_tabular_time(r, &time_str, x, y, time_pw, h, family, t_sz, fw, white, f.digit_w, f.colon_w);
                if time_a < 0.995 {
                    r.pop_layer();
                }
            }
            if self.ctrl_passthrough {
                r.pop_layer();
            }
            r.pop_bar_clip();
        }

        self.bar_repaint.next_frame()
    }

/// Top Bar: full-month calendar popup under the date pill — the same liquid glass, real-time
    /// blur and album-art tint as the music popup; it grows out of the date pill. Returns the area
    /// to present this frame.
    fn rem_unfocus(&mut self, effects: &mut Vec<UiEffect>) {
        if !self.rem_focused {
            return;
        }
        self.rem_focused = false;
        effects.push(UiEffect::SetFocusable(false));
        // The calendar stayed open while typing: close it if the cursor has left.
        if self.cal_open && !self.cal_hover {
            let ms = self.config.auto_collapse_ms as u64;
            self.cal_close_at = Some(Instant::now() + std::time::Duration::from_millis(ms));
        }
        self.dirty = true;
    }

    /// The window lost keyboard focus (the user clicked another app).
    pub fn on_deactivated(&mut self) -> Vec<UiEffect> {
        let mut effects = Vec::new();
        self.rem_unfocus(&mut effects);
        if self.wifi_pw_focused {
            self.wifi_pw_focused = false;
            effects.push(UiEffect::SetFocusable(false));
            self.dirty = true;
        }
        if self.focused_field.is_some() {
            self.commit_focused_field(&mut effects);
            effects.push(UiEffect::SetFocusable(false));
            self.dirty = true;
        }
        effects
    }

    /// Right click (Island DIPs): Task Manager on the RAM / CPU / GPU pills, the Wi-Fi network
    /// menu.
    pub fn on_right_click(&mut self, x: f32, y: f32) -> Vec<UiEffect> {
        if self.bar_mode && self.bar_sys_rects.iter().flatten().any(|&r| self.bar_reach(r).contains(x, y)) {
            return vec![UiEffect::OpenFilePath("taskmgr.exe".to_string())];
        }
        let hit = self
            .widgets
            .iter()
            .rev()
            .find(|w| w.rect.contains(x, y))
            .map(|w| w.action.clone());
        let had_menu = self.wifi_menu.take().is_some();
        if let Some(WidgetAction::TrayIcon(key)) = hit {
            self.tray_press = Some((key, true));
            return Vec::new();
        }
        if let (Some(WidgetAction::WifiRow(i)), Some(pop)) = (hit, self.pop_rect) {
            if let Some(n) = self.bar_data.wifi_nets.get(i) {
                if n.connected || !n.profile.is_empty() {
                    self.wifi_menu = Some((n.ssid.clone(), x - pop.x, y - pop.y));
                }
            }
        }
        self.dirty |= had_menu || self.wifi_menu.is_some();
        Vec::new()
    }

    /// A mouse button let go (Island DIPs): the click on a tray icon pressed with it.
    pub fn on_tray_release(&mut self, x: f32, y: f32, right: bool) -> Vec<UiEffect> {
        let Some((key, was_right)) = self.tray_press else {
            return Vec::new();
        };
        if was_right != right {
            return Vec::new();
        }
        self.tray_press = None;
        let over = self
            .widgets
            .iter()
            .rev()
            .find(|w| w.rect.contains(x, y))
            .is_some_and(|w| matches!(w.action, WidgetAction::TrayIcon(k) if k == key));
        if !over {
            return Vec::new();
        }
        if right {
            // As Windows' own tray: the popup stays while the app's menu is up.
            self.tray_menu_at = Some(Instant::now());
            self.pop_close_at = None;
            return vec![UiEffect::TrayClick(key, 1)];
        }
        let now = Instant::now();
        let double = self.tray_last_click.is_some_and(|(k, t)| {
            k == key && now.duration_since(t) < std::time::Duration::from_millis(450)
        });
        self.tray_last_click = (!double).then_some((key, now));
        vec![UiEffect::TrayClick(key, if double { 2 } else { 0 })]
    }

    /// The tray icon's menu is gone (the mouse went to another app's window): the popup closes
    /// as it would on leaving it.
    pub fn tray_menu_done(&mut self) {
        if self.tray_menu_at.take().is_some() && self.pop_open && self.bar_pop == Some(BarPop::Tray) {
            let ms = self.config.auto_collapse_ms as u64;
            if self.config.instant_collapse {
                self.close_bar_pop();
            } else if self.pop_close_at.is_none() {
                self.pop_close_at = Some(Instant::now() + std::time::Duration::from_millis(ms));
                self.dirty = true;
            }
        }
    }

    /// Wi-Fi rows that fit the popup: (first, count, password row shown). While a password is
    /// typed the list scrolls so that network stays visible.
    fn wifi_rows(&self) -> (usize, usize, bool) {
        let nets = &self.bar_data.wifi_nets;
        let pw_idx = self
            .wifi_pw_for
            .as_ref()
            .and_then(|s| nets.iter().position(|n| &n.ssid == s));
        let extra = if pw_idx.is_some() { 46.0 } else { 0.0 };
        let cap = (((self.pop_max_h - 62.0 - extra - 54.0) / 34.0).floor() as usize).clamp(1, 8);
        let count = nets.len().min(cap);
        let skip = pw_idx.map_or(0, |p| (p + 1).saturating_sub(count));
        (skip, count, pw_idx.is_some())
    }

    /// Whether the cursor is over `rect`, which is drawn differently then: remembered, so moving
    /// the mouse redraws only when it enters or leaves such a rect (`on_mouse_move`).
    fn hover_at(&mut self, rect: RectF) -> bool {
        self.hover_zones.push(rect);
        rect.contains(self.mouse_x, self.mouse_y)
    }

    /// What the Bluetooth switch shows: the state clicked for while the radio gets there.
    fn bt_shown_on(&self) -> bool {
        match self.bt_pending {
            Some((on, _)) => on,
            None => self.bar_data.bt_radio_on == Some(true),
        }
    }

    fn bt_rows(&self) -> usize {
        let cap = (((self.pop_max_h - 62.0 - 54.0) / 42.0).floor() as usize).clamp(1, 8);
        self.bar_data.bt_devices.len().min(cap)
    }

    fn wifi_menu_items(&self) -> Vec<u8> {
        let Some(n) = self
            .wifi_menu
            .as_ref()
            .and_then(|(ssid, _, _)| self.bar_data.wifi_nets.iter().find(|n| &n.ssid == ssid))
        else {
            return Vec::new();
        };
        let mut items = vec![if n.connected { WIFI_MENU_DISCONNECT } else { WIFI_MENU_CONNECT }];
        items.push(WIFI_MENU_PROPERTIES);
        if !n.profile.is_empty() {
            items.push(WIFI_MENU_FORGET);
            items.push(WIFI_MENU_AUTO);
        }
        items
    }

    fn wifi_pw_unfocus(&mut self, effects: &mut Vec<UiEffect>) {
        if self.wifi_pw_focused {
            self.wifi_pw_focused = false;
            effects.push(UiEffect::SetFocusable(false));
        }
    }

    /// Joins the network the password is typed for.
    fn wifi_pw_connect(&mut self, effects: &mut Vec<UiEffect>) {
        let Some(ssid) = self.wifi_pw_for.clone() else {
            return;
        };
        if self.wifi_pw.chars().count() < 8 {
            return;
        }
        if let Some(n) = self.bar_data.wifi_nets.iter().find(|n| n.ssid == ssid) {
            effects.push(UiEffect::WifiCmd(crate::widgets::WifiCmd::Connect {
                ssid: n.ssid.clone(),
                profile: String::new(),
                password: Some(std::mem::take(&mut self.wifi_pw)),
                auth: n.auth,
                cipher: n.cipher,
            }));
            self.bar_data.wifi_connecting = Some(n.ssid.clone());
            self.bar_data.wifi_failed = None;
        }
        self.wifi_pw_unfocus(effects);
        self.dirty = true;
    }

    /// The day the reminder list shows (and new reminders default to).
    fn rem_day(&self) -> (i32, u32, u32) {
        self.cal_sel.unwrap_or_else(|| {
            let t = local_time_parts();
            (t.0 as i32, t.1 as u32, t.2 as u32)
        })
    }

    fn rem_parse_preview(&self) -> Option<crate::reminders::Parsed> {
        let t = local_time_parts();
        let now = (t.0 as i32, t.1 as u32, t.2 as u32, t.4 as u32, t.5 as u32);
        crate::reminders::parse(&self.rem_input, now, self.rem_day())
    }

    fn rem_add(&mut self) {
        let Some(p) = self.rem_parse_preview() else {
            return;
        };
        let id = self.reminders.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        self.reminders.push(crate::reminders::Reminder {
            id,
            text: p.text,
            year: p.year,
            month: p.month,
            day: p.day,
            hour: p.hour,
            minute: p.minute,
            fired: false,
            missed: false,
        });
        self.reminders.sort_by_key(|r| r.stamp());
        self.rem_input.clear();
        // Show the day it landed on.
        let t = local_time_parts();
        let today = (t.0 as i32, t.1 as u32, t.2 as u32);
        self.cal_sel = ((p.year, p.month, p.day) != today).then_some((p.year, p.month, p.day));
        self.rem_show_day = true;
        self.cal_view = ((p.year, p.month) != (today.0, today.1)).then_some((p.year, p.month));
        self.save_reminders();
    }

    fn save_reminders(&mut self) {
        let list = self.reminders.clone();
        let _ = std::thread::Builder::new()
            .name("reminders-save".into())
            .spawn(move || crate::reminders::save(&list));
        self.schedule_reminders();
        self.dirty = true;
    }

    /// Before the calendar opens: what was over on an earlier day is gone.
    fn drop_old_reminders(&mut self) {
        let before = self.reminders.len();
        keep_current(&mut self.reminders);
        if self.reminders.len() != before {
            self.save_reminders();
        }
    }

    fn schedule_reminders(&mut self) {
        let t = local_time_parts();
        let now_s = crate::reminders::now_stamp((t.0 as i32, t.1 as u32, t.2 as u32, t.4 as u32, t.5 as u32))
            * 60
            + t.6 as i64;
        self.rem_next_at = self
            .reminders
            .iter()
            .filter(|r| !r.fired)
            .map(|r| r.stamp() * 60)
            .min()
            .map(|at| Instant::now() + std::time::Duration::from_secs((at - now_s).max(0) as u64));
    }

    /// Shows reminders that are due on the Island (ones missed by more than 6 hours, e.g. while
    /// the PC was off, only stay in the list).
    fn fire_due_reminders(&mut self) {
        let t = local_time_parts();
        let now = crate::reminders::now_stamp((t.0 as i32, t.1 as u32, t.2 as u32, t.4 as u32, t.5 as u32));
        let mut show: Option<crate::reminders::Reminder> = None;
        let mut changed = false;
        for r in self.reminders.iter_mut().filter(|r| !r.fired && r.stamp() <= now) {
            r.fired = true;
            changed = true;
            r.missed = now - r.stamp() > 360;
            if !r.missed {
                show = Some(r.clone());
            }
        }
        if let Some(r) = show {
            let lang = Lang::from_code(&self.config.language);
            let app = match lang {
                Lang::Vi => "Nhắc nhở",
                Lang::Zh => "提醒",
                _ => "Reminder",
            };
            self.active_notif = Some(NotifBanner {
                id: 0x5245_4d00 + r.id,
                app_name: app.to_string(),
                title: r.text.clone(),
                body: format!("{:02}:{:02}", r.hour, r.minute),
                accent_hex: "#FF9F0A",
                badge_text: "!",
                ..Default::default()
            });
            let dur = self.config.notif_duration_ms.clamp(10_000, 15_000) as u64;
            self.notif_until = Some(Instant::now() + std::time::Duration::from_millis(dur));
        }
        if changed {
            self.save_reminders();
        } else {
            self.schedule_reminders();
        }
        self.dirty = true;
    }

    /// Every reminder under the line of its day, oldest first. The picked day is always there,
    /// also with nothing on it. Returns the lines and the height they take.
    fn rem_lines(&self) -> (Vec<RemLine>, f32) {
        let mut out = Vec::with_capacity(self.reminders.len() * 2 + 2);
        let mut y = 0.0;
        let add_day = |out: &mut Vec<RemLine>, y: &mut f32, day, empty: bool| {
            if !out.is_empty() {
                *y += REM_DAY_GAP;
            }
            out.push(RemLine { y: *y, day, what: RemWhat::Day });
            *y += REM_DAY_H;
            if empty {
                out.push(RemLine { y: *y, day, what: RemWhat::Nothing });
                *y += REM_ROW_H;
            }
        };
        let mut picked = self.cal_sel;
        let mut last = None;
        for (i, rm) in self.reminders.iter().enumerate() {
            let day = (rm.year, rm.month, rm.day);
            if last != Some(day) {
                if let Some(p) = picked.filter(|p| *p <= day) {
                    if p < day {
                        add_day(&mut out, &mut y, p, true);
                    }
                    picked = None;
                }
                add_day(&mut out, &mut y, day, false);
                last = Some(day);
            }
            out.push(RemLine { y, day, what: RemWhat::Item(i) });
            y += REM_ROW_H;
        }
        if let Some(p) = picked {
            add_day(&mut out, &mut y, p, true);
        }
        (out, y)
    }

    /// Left side of the calendar popup: every reminder, day by day, and the input.
    #[allow(clippy::too_many_arguments)]
    fn draw_reminders_panel(
        &mut self,
        r: &mut NativeRenderer,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        (x, y, w, h): (f32, f32, f32, f32),
        ca: f32,
        lang: Lang,
    ) {
        let pad = 18.0;
        let white = |a: f32| Rgba::new(1.0, 1.0, 1.0, a * ca);
        let (mx, my) = (self.mouse_x, self.mouse_y);
        let interactive = ca > 0.5;
        let t = local_time_parts();
        let today = (t.0 as i32, t.1 as u32, t.2 as u32);
        let (title, empty) = match lang {
            Lang::Vi => ("Nhắc nhở", "Chưa có lời nhắc"),
            Lang::Zh => ("提醒", "暂无提醒"),
            _ => ("Reminders", "No reminders"),
        };
        r.draw_text(title, x + pad, y + 12.0, w - pad * 2.0, 28.0, family, 16.0 * fscale, 700, white(0.98), TextAlign::Left, crisp);

        // Input (bottom) and the parse preview right above it
        let in_h = 34.0;
        let in_rect = RectF { x: x + pad - 4.0, y: y + h - 14.0 - in_h, w: w - pad * 2.0 + 8.0, h: in_h };
        let preview = if self.rem_focused { self.rem_parse_preview() } else { None };
        let list_bottom = in_rect.y - if preview.is_some() { 26.0 } else { 8.0 };

        // Reminders, day by day: only the lines in view are drawn
        let view = RectF { x: x + 4.0, y: y + 40.0, w: w - 4.0, h: list_bottom - y - 40.0 };
        let (lines, total_h) = self.rem_lines();
        self.rem_panel = Some(RectF { x, y, w, h });
        self.rem_scroll_max = (total_h - view.h).max(0.0);
        let picked = self.rem_day();
        if std::mem::take(&mut self.rem_show_day) {
            self.rem_scroll_to = match self.cal_sel {
                Some(d) => lines.iter().find(|l| l.day >= d).map_or(0.0, |l| l.y),
                None => 0.0,
            };
            if self.cal_t < 0.99 {
                self.rem_scroll = self.rem_scroll_to;
            }
        }
        self.rem_scroll_to = self.rem_scroll_to.min(self.rem_scroll_max);
        self.rem_scroll = self.rem_scroll.min(self.rem_scroll_max);
        let time_col = Rgba::new(
            (accent.r * 0.55 + 0.45).min(1.0),
            (accent.g * 0.55 + 0.45).min(1.0),
            (accent.b * 0.55 + 0.45).min(1.0),
            ca,
        );
        // A line partly out of view fades instead of showing cut letters
        let shown = |ry: f32, h: f32| {
            (((ry + h).min(view.y + view.h) - ry.max(view.y)) / h).clamp(0.0, 1.0)
        };
        let quiet = |r: &mut NativeRenderer, ry: f32| {
            r.draw_text(empty, x + pad + 2.0, ry, w - pad * 2.0, REM_ROW_H - 4.0, family, 12.0 * fscale, 500, white(0.42 * shown(ry, REM_ROW_H - 4.0)), TextAlign::Left, crisp);
        };
        r.push_rect_clip(view.x, view.y, view.w, view.h);
        if lines.is_empty() {
            quiet(r, view.y);
        }
        for line in &lines {
            let ry = view.y + line.y - self.rem_scroll;
            if ry + REM_ROW_H < view.y {
                continue;
            }
            if ry > view.y + view.h {
                break;
            }
            let i = match line.what {
                RemWhat::Day => {
                    let (dy, dm, dd) = line.day;
                    let mut txt = calendar_today_line(lang, weekday_of(dy, dm, dd) as u16, dd as u16, dm as u16, dy as u16);
                    if line.day == today {
                        let word = match lang {
                            Lang::Vi => "Hôm nay",
                            Lang::Zh => "今天",
                            _ => "Today",
                        };
                        txt = format!("{word} · {txt}");
                    }
                    // New reminders land on the bright one unless they name a day
                    let a = shown(ry, 18.0);
                    let col = if line.day == picked {
                        time_col.with_alpha(ca * a)
                    } else {
                        white(a * if line.day < today { 0.42 } else { 0.62 })
                    };
                    r.draw_text(&txt, x + pad, ry, w - pad * 2.0, 18.0, family, 11.5 * fscale, 600, col, TextAlign::Left, crisp);
                    continue;
                }
                RemWhat::Nothing => {
                    quiet(r, ry);
                    continue;
                }
                RemWhat::Item(i) => i,
            };
            let row = RectF { x: x + pad - 6.0, y: ry, w: w - pad * 2.0 + 12.0, h: REM_ROW_H - 4.0 };
            // Its part in view: moving onto it or off it redraws the highlight.
            let (y0, y1) = (row.y.max(view.y), (row.y + row.h).min(view.y + view.h));
            let hov = y1 > y0 && self.hover_at(RectF { y: y0, h: y1 - y0, ..row });
            let rm = &self.reminders[i];
            if hov {
                r.fill_rounded_rect(row.x, row.y, row.w, row.h, 10.0, white(0.08));
            }
            let a = shown(ry, row.h) * if rm.fired && !rm.missed { 0.45 } else { 1.0 };
            let time = format!("{:02}:{:02}", rm.hour, rm.minute);
            r.draw_text(&time, row.x + 8.0, ry, 44.0, row.h, family, 12.0 * fscale, 700, time_col.with_alpha(ca * a), TextAlign::Left, crisp);
            r.draw_text(&ellipsize_chars(&rm.text, 24), row.x + 54.0, ry, row.w - 54.0 - 26.0, row.h, family, 12.5 * fscale, 600, white(0.92 * a), TextAlign::Left, crisp);
            if hov {
                let id = rm.id;
                let cx = row.x + row.w - 14.0;
                let cy = ry + row.h * 0.5;
                let del = RectF { x: cx - 10.0, y: cy - 10.0, w: 20.0, h: 20.0 };
                let dh = del.contains(mx, my);
                if dh {
                    r.fill_circle(cx, cy, 9.0, Rgba::new(1.0, 0.35, 0.35, 0.30 * ca));
                }
                let c = if dh { Rgba::new(1.0, 0.55, 0.55, ca) } else { r.ink(white(0.6)) };
                r.draw_line(cx - 3.5, cy - 3.5, cx + 3.5, cy + 3.5, 1.5, c);
                r.draw_line(cx + 3.5, cy - 3.5, cx - 3.5, cy + 3.5, 1.5, c);
                if interactive {
                    self.widgets.push(HitItem { rect: del, action: WidgetAction::RemDelete(id) });
                }
            }
        }
        r.pop_rect_clip();
        if self.rem_scroll_max > 1.0 {
            let len = (view.h * view.h / total_h).max(24.0);
            let off = (view.h - len) * (self.rem_scroll / self.rem_scroll_max);
            r.fill_rounded_rect(x + w - 8.0, view.y + off, 3.0, len, 1.5, white(0.28));
        }

        if let Some(p) = preview.as_ref() {
            let when = if (p.year, p.month, p.day) == (t.0 as i32, t.1 as u32, t.2 as u32) {
                day_line_short(lang, None)
            } else {
                day_line_short(lang, Some((p.day, p.month)))
            };
            let line = format!("→ {:02}:{:02} · {}", p.hour, p.minute, when);
            r.draw_text(&line, in_rect.x + 6.0, in_rect.y - 22.0, in_rect.w - 12.0, 18.0, family, 11.5 * fscale, 600, time_col, TextAlign::Left, crisp);
        }

        let in_hov = in_rect.contains(mx, my);
        let fill = if self.rem_focused { 0.13 } else if in_hov { 0.10 } else { 0.07 };
        r.fill_rounded_rect(in_rect.x, in_rect.y, in_rect.w, in_rect.h, in_h * 0.5, white(fill));
        let stroke = if self.rem_focused { accent.with_alpha(0.85 * ca) } else { white(0.14) };
        r.draw_rounded_rect(in_rect.x + 0.5, in_rect.y + 0.5, in_rect.w - 1.0, in_rect.h - 1.0, in_h * 0.5, 1.0, stroke);
        let can_add = !self.rem_input.trim().is_empty();
        let btn_r = 12.0;
        let btn_c = (in_rect.x + in_rect.w - 5.0 - btn_r, in_rect.y + in_h * 0.5);
        let tx = in_rect.x + 14.0;
        let tw = in_rect.w - 14.0 - if can_add { btn_r * 2.0 + 10.0 } else { 12.0 };
        let sz = 12.5 * fscale;
        if self.rem_input.is_empty() {
            // Empty field: a "+" (the caret while typing) and an example of what to type
            let px = tx + 4.0;
            let py = in_rect.y + in_h * 0.5;
            if self.rem_focused {
                r.draw_line(tx + 1.5, in_rect.y + 9.0, tx + 1.5, in_rect.y + in_h - 9.0, 1.5, accent.with_alpha(ca));
            } else {
                r.draw_line(px - 4.5, py, px + 4.5, py, 1.6, r.ink(white(0.45)));
                r.draw_line(px, py - 4.5, px, py + 4.5, 1.6, r.ink(white(0.45)));
            }
            use crate::reminders::{EXAMPLE_EN, EXAMPLE_VI};
            let hint = match lang {
                Lang::Vi => format!("Thêm lời nhắc ({EXAMPLE_VI})"),
                Lang::Zh => format!("例如 {EXAMPLE_EN}（日/月）"),
                _ => format!("e.g. {EXAMPLE_EN} (day/month)"),
            };
            let (hx, hw) = (px + 11.0, tw - 15.0);
            let hint_sz = sz * (hw / r.measure_text_width(&hint, family, sz, 500).max(1.0)).min(1.0);
            r.draw_text(&hint, hx, in_rect.y, hw + 8.0, in_h, family, hint_sz, 500, white(0.42), TextAlign::Left, crisp);
        } else {
            // Show the end of long input, with a steady caret
            let mut shown: &str = &self.rem_input;
            let mut tw_now = r.measure_text_width(shown, family, sz, 500);
            while tw_now > tw - 6.0 && !shown.is_empty() {
                let cut = shown.char_indices().nth(1).map_or(shown.len(), |(i, _)| i);
                shown = &shown[cut..];
                tw_now = r.measure_text_width(shown, family, sz, 500);
            }
            r.draw_text(shown, tx, in_rect.y, tw, in_h, family, sz, 500, white(0.95), TextAlign::Left, crisp);
            if self.rem_focused {
                let cx = tx + tw_now + 1.5;
                r.draw_line(cx, in_rect.y + 9.0, cx, in_rect.y + in_h - 9.0, 1.5, accent.with_alpha(ca));
            }
        }
        if interactive {
            self.widgets.push(HitItem { rect: in_rect, action: WidgetAction::RemFocus });
        }
        if can_add {
            let rect = RectF { x: btn_c.0 - btn_r, y: btn_c.1 - btn_r, w: btn_r * 2.0, h: btn_r * 2.0 };
            let bh = rect.contains(mx, my);
            let ok = preview.is_some() || !self.rem_focused;
            r.fill_circle(btn_c.0, btn_c.1, btn_r, if ok { accent.with_alpha((if bh { 1.0 } else { 0.85 }) * ca) } else { white(0.12) });
            let c = r.ink(white(0.98));
            r.draw_line(btn_c.0 - 5.0, btn_c.1, btn_c.0 + 5.0, btn_c.1, 1.8, c);
            r.draw_line(btn_c.0, btn_c.1 - 5.0, btn_c.0, btn_c.1 + 5.0, 1.8, c);
            if interactive {
                self.widgets.push(HitItem { rect, action: WidgetAction::RemAdd });
            }
        }
    }

    fn render_calendar(
        &mut self,
        r: &mut NativeRenderer,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
    ) -> Option<RectF> {
        let t = self.cal_t;
        let geo = match (self.bar_rect, self.bar_date_rect) {
            (Some(bar), Some(pill)) if self.bar_mode && t > 0.001 => Some((bar, pill)),
            _ => None,
        };
        let Some((bar, pill)) = geo else {
            self.cal_rect = None;
            if self.cal_tail > 0 {
                self.cal_tail -= 1;
                return self.cal_last_area;
            }
            return None;
        };
        let lang = Lang::from_code(&self.config.language);

        // Target geometry (canvas DIPs)
        let pad = 18.0;
        let cell_h = 32.0;
        // Month grid (right) + reminders panel growing out to its left
        let grid_w = 300.0;
        let rem_w = 250.0;
        let pw = grid_w + rem_w;
        let ph = 94.0 + cell_h * 6.0 + 14.0;
        let prad = 26.0;
        let grid_x = (pill.x + pill.w * 0.5 - grid_w * 0.5)
            .min(bar.x + bar.w - grid_w - 2.0)
            .max(bar.x + 2.0 + rem_w);
        let tx = grid_x - rem_w;
        let ty = bar.y + bar.h + 6.0;

        // Morph out of the date pill
        let e = t.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let x = lerp(pill.x, tx);
        let y = lerp(pill.y, ty);
        let w = lerp(pill.w, pw);
        let h = lerp(pill.h, ph);
        let rad = lerp(pill.h * 0.5, prad);
        let g = ((h - pill.h) / 40.0).clamp(0.0, 1.0);
        let glass_op = g * g * (3.0 - 2.0 * g);
        self.cal_rect = Some(RectF { x, y, w, h });

        self.sync_panel(0, Some((x, y, w, h, rad)), glass_op);
        let clipped = r.push_frame_clip();
        let art_op = if self.config.ambient_glow && self.media.has_session {
            0.58
        } else {
            0.0
        };
        let art = if art_op > 0.0 { self.art.as_ref() } else { None };
        if glass_op > 0.005 {
            let fading = glass_op < 0.995;
            if fading {
                r.push_opacity_layer_in(glass_op, (x - 12.0, y - 8.0, w + 24.0, h + 26.0));
            }
            r.draw_liquid_capsule(
                x,
                y,
                w,
                h,
                rad,
                &self.config.glass_preset,
                self.config.glass_opacity,
                self.config.specular_intensity,
                self.config.shadow_intensity,
                false,
                art,
                art_op,
            );
            if fading {
                r.pop_layer();
            }
        }

        let ca = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
        if ca > 0.01 {
            r.push_rect_clip(x, y, w, h);
            let white = |a: f32| Rgba::new(1.0, 1.0, 1.0, a * ca);
            // Reminders panel on the left, month grid on the right
            let left_w = (w - grid_w).max(0.0);
            if left_w > 40.0 {
                self.draw_reminders_panel(r, family, fscale, crisp, accent, (x, y, left_w, h), ca, lang);
                r.draw_line(x + left_w, y + 18.0, x + left_w, y + h - 18.0, 1.0, white(0.10));
            }
            let x = x + left_w;
            let w = w - left_w;
            let (vy, vm) = self.cal_month();
            let now = local_time_parts();
            let (cy0, cm0, cd0) = (now.0 as i32, now.1 as u32, now.2 as u32);
            let mx = self.mouse_x;
            let my = self.mouse_y;

            // Header: month + year (click = back to this month) and month buttons
            let title_rect = RectF {
                x: x + pad,
                y: y + 12.0,
                w: w - pad * 2.0 - 70.0,
                h: 28.0,
            };
            r.draw_text(
                &calendar_month_title(lang, vy, vm),
                title_rect.x,
                title_rect.y,
                title_rect.w,
                title_rect.h,
                family,
                16.0 * fscale,
                700,
                white(0.98),
                TextAlign::Left,
                crisp,
            );
            r.draw_text(
                &calendar_today_line(lang, now.3, now.2, now.1, now.0),
                x + pad,
                y + 40.0,
                w - pad * 2.0,
                18.0,
                family,
                11.5 * fscale,
                500,
                white(0.62),
                TextAlign::Left,
                crisp,
            );
            let btn_r = 13.0;
            let next_c = (x + w - pad - btn_r, y + 26.0);
            let prev_c = (next_c.0 - btn_r * 2.0 - 6.0, next_c.1);
            for (c, is_next) in [(prev_c, false), (next_c, true)] {
                let rect = RectF {
                    x: c.0 - btn_r,
                    y: c.1 - btn_r,
                    w: btn_r * 2.0,
                    h: btn_r * 2.0,
                };
                let hov = self.hover_at(rect);
                r.draw_glass_circle_btn(c.0, c.1, btn_r, hov, false, false, accent);
                let col = r.ink(white(0.92));
                let d = if is_next { 1.0 } else { -1.0 };
                r.draw_line(c.0 - 2.0 * d, c.1 - 4.5, c.0 + 2.5 * d, c.1, 1.8, col);
                r.draw_line(c.0 + 2.5 * d, c.1, c.0 - 2.0 * d, c.1 + 4.5, 1.8, col);
                if ca > 0.5 {
                    self.widgets.push(HitItem {
                        rect,
                        action: if is_next {
                            WidgetAction::CalNextMonth
                        } else {
                            WidgetAction::CalPrevMonth
                        },
                    });
                }
            }
            if ca > 0.5 && self.cal_view.is_some() {
                self.widgets.push(HitItem {
                    rect: title_rect,
                    action: WidgetAction::CalThisMonth,
                });
            }

            // Weekday header + 6-week grid (Monday first)
            let cell_w = (w - pad * 2.0) / 7.0;
            for (i, lbl) in calendar_weekday_labels(lang).iter().enumerate() {
                r.draw_text(
                    lbl,
                    x + pad + cell_w * i as f32,
                    y + 68.0,
                    cell_w,
                    20.0,
                    family,
                    10.5 * fscale,
                    700,
                    if i >= 5 { white(0.42) } else { white(0.55) },
                    TextAlign::Center,
                    crisp,
                );
            }
            let first_col = (weekday_of(vy, vm, 1) + 6) % 7;
            let dim = days_in_month(vy, vm);
            let (py_, pm_) = if vm == 1 { (vy - 1, 12) } else { (vy, vm - 1) };
            let prev_dim = days_in_month(py_, pm_);
            let gy = y + 94.0;
            let mut buf = String::new();
            let mut has_rem = [false; 32];
            for rm in self.reminders.iter().filter(|r| (r.year, r.month) == (vy, vm)) {
                has_rem[rm.day.min(31) as usize] = true;
            }
            let sel = self.cal_sel;
            for cell in 0..42u32 {
                let col = cell % 7;
                let row = cell / 7;
                let (day, in_month) = if cell < first_col {
                    (prev_dim - (first_col - 1 - cell), false)
                } else if cell - first_col < dim {
                    (cell - first_col + 1, true)
                } else {
                    (cell - first_col - dim + 1, false)
                };
                let ccx = x + pad + cell_w * (col as f32 + 0.5);
                let ccy = gy + cell_h * (row as f32 + 0.5);
                let is_today = in_month && vy == cy0 && vm == cm0 && day == cd0;
                let hov = in_month
                    && (mx - ccx).abs() < cell_w * 0.5
                    && (my - ccy).abs() < cell_h * 0.5;
                if is_today {
                    r.fill_circle(ccx, ccy, 14.0, accent.with_alpha(0.92 * ca));
                } else if hov {
                    r.fill_circle(ccx, ccy, 14.0, white(0.12));
                }
                if in_month && sel == Some((vy, vm, day)) {
                    r.draw_circle(ccx, ccy, 13.5, 1.5, accent.with_alpha(0.95 * ca));
                }
                if in_month && has_rem[day as usize] {
                    let dot = if is_today { white(0.95) } else { accent.with_alpha(0.95 * ca) };
                    r.fill_circle(ccx, ccy + 10.0, 1.8, dot);
                }
                if in_month && ca > 0.5 {
                    self.widgets.push(HitItem {
                        rect: RectF {
                            x: ccx - cell_w * 0.5,
                            y: ccy - cell_h * 0.5,
                            w: cell_w,
                            h: cell_h,
                        },
                        action: WidgetAction::CalPickDay(vy, vm, day),
                    });
                }
                let col_txt = if is_today {
                    white(1.0)
                } else if !in_month {
                    white(0.26)
                } else if col >= 5 {
                    white(0.70)
                } else {
                    white(0.92)
                };
                buf.clear();
                use std::fmt::Write as _;
                let _ = write!(buf, "{day}");
                r.draw_text(
                    &buf,
                    ccx - cell_w * 0.5,
                    ccy - cell_h * 0.5,
                    cell_w,
                    cell_h,
                    family,
                    12.5 * fscale,
                    if is_today { 700 } else { 600 },
                    col_txt,
                    TextAlign::Center,
                    crisp,
                );
            }
            r.pop_rect_clip();
        }
        if clipped {
            r.pop_rect_clip();
        }

        // Present the popup + its shadow (and keep clearing it for a few frames after it closes)
        let area = union_rectf(
            RectF {
                x: x - 14.0,
                y: y - 10.0,
                w: w + 28.0,
                h: h + 30.0,
            },
            pill,
        );
        self.cal_last_area = Some(match self.cal_last_area {
            Some(prev) if self.cal_tail > 0 => union_rectf(prev, area),
            _ => area,
        });
        self.cal_tail = 3;
        self.cal_last_area
    }

    /// Top Bar widget pills (Recycle Bin, Bluetooth, Wi-Fi, RAM+CPU) and their popup under the
    /// cursor (Island canvas DIPs). Opens the hover popups (Recycle Bin, System Monitor) after the
    /// hover delay, closes any popup once the cursor has left both its pill and the popup, and
    /// returns whether the cursor is over any of them (the window must take the mouse there).
    pub fn update_bar_pop_hover(&mut self, x: f32, y: f32) -> bool {
        if !self.bar_mode {
            return false;
        }
        let now = Instant::now();
        let pill_at = BarPop::ALL.into_iter().find(|&k| self.bar_pills_hit(k, x, y));
        let over_pop = match (self.bar_pop, self.pop_rect.filter(|_| self.pop_t > 0.05)) {
            (Some(k), Some(p)) if self.pop_open => {
                p.contains(x, y)
                    || self.bar_pills[k.idx()].is_some_and(|pill| {
                        // The strip between the pill and the popup, so the cursor can travel
                        // down into it.
                        let l = pill.x.max(p.x);
                        let rr = (pill.x + pill.w).min(p.x + p.w);
                        RectF {
                            x: l,
                            y: pill.y,
                            w: (rr - l).max(0.0),
                            h: (p.y - pill.y + 1.0).max(0.0),
                        }
                        .contains(x, y)
                    })
            }
            _ => false,
        };
        let on_own_pill = self.pop_open && pill_at.is_some() && pill_at == self.bar_pop;
        let typing = self.wifi_pw_focused && self.bar_pop == Some(BarPop::Wifi);
        let inside = over_pop || on_own_pill || typing;
        // On its way from the pill to the popup (diagonally, across the bar beside the pill).
        let grace = self.aim_grace_ms(x, y);
        let aim_until = match (self.bar_pop, self.pop_rect.filter(|_| self.pop_t > 0.05)) {
            (Some(k), Some(p)) if self.pop_open => match self.bar_pills[k.idx()] {
                Some(pill) => aim_step(&mut self.pop_aim, inside, grace, pill.y, p, x, y),
                None => None,
            },
            _ => {
                self.pop_aim = pill_at.map(|_| HoverAim::on_pill(x, y));
                None
            }
        };
        let aiming = aim_until.is_some();
        if let Some(t) = aim_until {
            self.pop_close_at = Some(t);
        }
        if inside {
            self.pop_close_at = None;
            if over_pop {
                self.tray_menu_at = None;
            }
        }
        let menu_up = self.tray_menu_at.is_some() && self.bar_pop == Some(BarPop::Tray);
        match pill_at {
            // Those set to open on a click don't. Passing over a neighbour pill on the way to the
            // open popup doesn't switch to it.
            Some(k)
                if self.hover_opens(k.key())
                    && !on_own_pill
                    && !typing
                    && !aiming
                    && !self.cal_aiming =>
            {
                if self.pop_pending.map(|p| p.0) != Some(k) {
                    let delay = self.config.hover_open_delay_ms as u64;
                    self.pop_pending = Some((k, now + std::time::Duration::from_millis(delay)));
                    self.dirty = true;
                }
            }
            _ => self.pop_pending = None,
        }
        if !inside && !aiming && !menu_up && self.pop_open && self.pop_close_at.is_none() {
            if self.config.instant_collapse {
                self.close_bar_pop();
            } else {
                let ms = self.config.auto_collapse_ms as u64;
                self.pop_close_at = Some(now + std::time::Duration::from_millis(ms));
            }
        }
        if !over_pop && self.wifi_menu.is_some() {
            self.wifi_menu = None;
            self.dirty = true;
        }
        let on_tray = self.bar_tray_rect.is_some_and(|r| self.bar_reach(r).contains(x, y));
        pill_at.is_some() || over_pop || on_tray || aiming
    }

    fn open_bar_pop(&mut self, k: BarPop) {
        if self.bar_pop != Some(k) {
            self.pop_t = 0.0;
            self.pop_end_confirm = None;
            self.bin_empty_confirm = None;
            self.wifi_menu = None;
            self.sysmon_show_hidden = false;
        }
        self.bar_pop = Some(k);
        self.pop_open = true;
        self.pop_pending = None;
        self.pop_close_at = None;
        // One popup at a time (they share the blur panel)
        self.cal_open = false;
        self.cal_open_at = None;
        self.cal_close_at = None;
        self.cal_t = 0.0;
        self.dirty = true;
    }

    fn close_bar_pop(&mut self) {
        if self.pop_open && self.bar_pop == Some(BarPop::SysMon) {
            // The System Monitor sampled every process: give that memory back once it closes.
            self.idle_trim_at = Some(Instant::now() + std::time::Duration::from_millis(1500));
        }
        self.pop_open = false;
        self.pop_close_at = None;
        self.tray_menu_at = None;
        self.pop_end_confirm = None;
        self.bin_empty_confirm = None;
        self.dirty = true;
    }

    /// The `*_tail` frames only clear what a popup leaves behind once it is gone: an open, settled
    /// popup must not keep the frame loop running.
    fn pop_moving(&self) -> bool {
        let target = if self.pop_open && self.bar_mode { 1.0 } else { 0.0 };
        (self.pop_t - target).abs() > 0.001 || (self.pop_tail > 0 && self.pop_rect.is_none())
    }

    /// The Wi-Fi popup's scan icon is spinning.
    fn wifi_spinning(&self) -> bool {
        self.pop_t > 0.5 && self.bar_pop == Some(BarPop::Wifi) && self.bar_data.wifi_scanning
    }

    fn pop_animating(&self) -> bool {
        self.pop_moving() || self.wifi_spinning()
    }

    /// Top Bar: the window in front changed (None = the desktop).
    pub fn set_active_window(&mut self, a: Option<crate::widgets::ActiveWindow>) {
        // The app whose tray menu is up takes the foreground for it first; a later change means
        // the menu is done with (an item opened a window, or another app was clicked).
        if self.active_win != a
            && self.tray_menu_at.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(600))
        {
            self.tray_menu_at = None;
            if self.pop_open && self.bar_pop == Some(BarPop::Tray) {
                self.close_bar_pop();
            }
        }
        if self.active_win != a {
            self.active_win = a;
            if self.pop_open || self.pop_t > 0.0 {
                self.dirty = true;
            } else {
                self.bar_dirty = true;
            }
        }
    }

    /// Top Bar: the tray icons changed.
    pub fn set_tray_items(&mut self, mut items: Vec<crate::widgets::TrayItem>) {
        let stem = |s: &str| {
            let s = s.trim().to_ascii_lowercase();
            s.strip_suffix(".exe").map(str::to_string).unwrap_or(s)
        };
        let hidden: Vec<String> = self.config.tray_hidden.iter().map(|h| stem(h)).collect();
        if !hidden.is_empty() {
            items.retain(|i| !hidden.contains(&stem(&i.exe)));
        }
        self.tray_art
            .retain(|id, _| items.iter().any(|i| i.icon_id == *id));
        self.tray_items = items;
        if self.pop_open && self.bar_pop == Some(BarPop::Tray) {
            self.dirty = true;
        }
    }

    /// The newer version to tell of: not one the user skipped or put off.
    fn update_offer(&self) -> Option<&Offer> {
        self.update.offer.as_ref().filter(|o| {
            o.step != Step::Waits
                || (o.version != self.config.skipped_version && self.update_later.as_ref() != Some(&o.version))
        })
    }

    fn update_failed(&self) -> bool {
        self.update_offer().is_some_and(|o| o.step == Step::Failed)
    }

    pub fn on_update_news(&mut self, news: crate::update::News) {
        self.update = news;
        let asks = self.update_offer().is_some_and(|o| matches!(o.step, Step::Waits | Step::Failed));
        if !asks && self.pop_open && self.bar_pop == Some(BarPop::Update) {
            self.close_bar_pop();
        }
        if self.settings_open || self.pop_open {
            self.dirty = true;
        } else {
            self.bar_dirty = true;
        }
    }

    fn update_click(&mut self, act: UpdateAct, effects: &mut Vec<UiEffect>) {
        use crate::update::{Cmd, PAGE};
        let version = self.update.offer.as_ref().map(|o| o.version.clone());
        match act {
            UpdateAct::Now => effects.push(UiEffect::Update(Cmd::Fetch)),
            UpdateAct::Page => effects.push(UiEffect::OpenSettings(PAGE)),
            UpdateAct::Later => self.update_later = version,
            UpdateAct::Skip => {
                self.config.skipped_version = version.unwrap_or_default();
                effects.push(UiEffect::SaveConfig);
            }
            UpdateAct::Check => {
                // Asked for, so whatever there is is shown.
                self.update_later = None;
                if !self.config.skipped_version.is_empty() {
                    self.config.skipped_version.clear();
                    effects.push(UiEffect::SaveConfig);
                }
                effects.push(UiEffect::Update(Cmd::Check));
            }
            UpdateAct::Auto => {
                self.config.check_updates = !self.config.check_updates;
                if !self.config.check_updates {
                    self.update_later = version;
                }
                effects.push(UiEffect::SaveConfig);
            }
        }
        if self.pop_open && self.bar_pop == Some(BarPop::Update) {
            self.close_bar_pop();
        }
        self.dirty = true;
    }

    /// New Recycle Bin / Wi-Fi / Bluetooth / System Monitor data from the widget reader.
    pub fn on_bar_data(&mut self, data: crate::widgets::WidgetData) {
        if self.pop_want == crate::widgets::WANT_SYSMON && data.sysmon != self.bar_data.sysmon {
            let s = &data.sysmon;
            push_hist(&mut self.hist_gpu, data.gpu.unwrap_or(0.0));
            push_hist(&mut self.hist_disk, s.disk_active.unwrap_or(0.0));
            push_hist(&mut self.hist_net, (s.net_rx_s + s.net_tx_s) as f32);
            self.update_sysmon_rows(&data.sysmon.apps);
        }
        if let Some((on, at)) = self.bt_pending {
            // Done: there, or the worker gave up (busy ended), or long ago.
            let ended = self.bar_data.bt_busy && !data.bt_busy;
            if data.bt_radio_on == Some(on) || ended || at.elapsed() > std::time::Duration::from_secs(10) {
                self.bt_pending = None;
            }
        }
        if data.wifi_connecting.is_some() && self.wifi_pw_for == data.wifi_connecting {
            self.wifi_pw_for = None;
        }
        self.bar_data = data;
        // Only the bar's pills show it unless one of their popups is out.
        if self.pop_open || self.pop_t > 0.0 {
            self.dirty = true;
        } else {
            self.bar_dirty = true;
        }
    }

    /// Keyboard layouts: the one the window in front uses, and (when re-read) the installed list.
    pub fn set_kbd(&mut self, current: isize, list: Option<Vec<crate::widgets::KbdLayout>>) {
        let mut changed = false;
        if let Some(l) = list.filter(|l| *l != self.kbd_layouts) {
            self.kbd_layouts = l;
            changed = true;
        }
        if current != 0 && current != self.kbd_current {
            self.kbd_current = current;
            changed = true;
        }
        if changed {
            if self.pop_open || self.pop_t > 0.0 {
                self.dirty = true;
            } else {
                self.bar_dirty = true;
            }
        }
    }

    /// New CPU / RAM / battery readings: only the System Monitor popup shows them, of the popups.
    pub fn stats_changed(&mut self) {
        if self.pop_t > 0.0 && self.bar_pop == Some(BarPop::SysMon) {
            self.dirty = true;
        } else {
            self.bar_dirty = true;
        }
    }

    /// The clock ticked: the calendar shows the date, so it repaints on a new day only.
    pub fn clock_ticked(&mut self) {
        let day = local_time_parts().2;
        if day != self.bar_day {
            self.bar_day = day;
            self.dirty = true;
        } else {
            self.bar_dirty = true;
        }
    }

    /// System Monitor rows: the busiest apps the user hasn't hidden. While the cursor is over the
    /// list the rows keep their places (values still update) so a button stays under the cursor.
    fn update_sysmon_rows(&mut self, fresh: &[crate::widgets::AppUsage]) {
        let frozen = !self.sysmon_rows.is_empty()
            && self
                .pop_apps_rect
                .is_some_and(|r| r.contains(self.mouse_x, self.mouse_y));
        if frozen {
            for row in &mut self.sysmon_rows {
                if let Some(n) = fresh.iter().find(|a| a.name == row.name) {
                    *row = n.clone();
                }
            }
            return;
        }
        let hidden = &self.config.sysmon_hidden;
        self.sysmon_rows = fresh
            .iter()
            .filter(|a| !hidden.iter().any(|h| h.eq_ignore_ascii_case(&a.name)))
            .take(6)
            .cloned()
            .collect();
    }

    /// CPU / RAM history for the System Monitor sparklines (one point per stats update).
    pub fn push_stats_history(&mut self) {
        if self.bar_mode && self.config.show_sys_stats {
            push_hist(&mut self.hist_cpu, self.stats.cpu_percent as f32);
            push_hist(&mut self.hist_ram, self.stats.ram_percent as f32);
        }
    }

    /// Top Bar: the Recycle Bin / Bluetooth / Wi-Fi / System Monitor popup — the same liquid
    /// glass, blur and morph out of its pill as the calendar. Returns the area to present.
    fn render_bar_pop(
        &mut self,
        r: &mut NativeRenderer,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
    ) -> Option<RectF> {
        let t = self.pop_t;
        let geo = match (self.bar_rect, self.bar_pop) {
            (Some(bar), Some(k)) if self.bar_mode && t > 0.001 => {
                self.bar_pills[k.idx()].map(|pill| (bar, k, pill))
            }
            _ => None,
        };
        let Some((bar, kind, pill)) = geo else {
            self.pop_rect = None;
            if self.pop_tail > 0 {
                self.pop_tail -= 1;
                return self.pop_last_area;
            }
            return None;
        };
        let lang = Lang::from_code(&self.config.language);
        self.pop_max_h = CANVAS_H - (bar.y + bar.h + 6.0) - 10.0;
        let (pw, ph) = match kind {
            BarPop::Trash => (310.0, 132.0),
            BarPop::Update => (300.0, if self.update_failed() { 116.0 } else { 178.0 }),
            BarPop::Kbd => {
                let n = self.kbd_layouts.len().max(1) as f32;
                (300.0, (62.0 + n * 46.0 + 8.0 + 32.0 + 14.0).min(self.pop_max_h))
            }
            BarPop::Wifi => {
                let (_, count, pw_row) = self.wifi_rows();
                let n = count.max(1) as f32;
                let mut ph = 62.0 + n * 34.0 + if pw_row { 46.0 } else { 0.0 } + 8.0 + 32.0 + 14.0;
                if let Some((_, _, my)) = self.wifi_menu {
                    ph = ph.max(my + self.wifi_menu_items().len() as f32 * 30.0 + 22.0);
                }
                (300.0, ph.min(self.pop_max_h))
            }
            BarPop::Bluetooth => {
                let n = self.bt_rows().max(1) as f32;
                (300.0, 62.0 + n * 42.0 + 8.0 + 32.0 + 14.0)
            }
            BarPop::Tray => {
                let cols = TRAY_COLS;
                let rows = self.tray_items.len().div_ceil(cols).max(1) as f32;
                let ph = (62.0 + rows * TRAY_CELL + 40.0).min(self.pop_max_h);
                (TRAY_CELL * cols as f32 + 32.0, ph)
            }
            BarPop::Privacy => {
                // As wide as its longest line, with even padding all round.
                let rows = self.privacy_rows(lang);
                let text_w = rows.iter().fold(0.0f32, |m, (_, name, apps)| {
                    m.max(r.measure_text_width(name, family, 13.5 * fscale, 700))
                        .max(r.measure_text_width(apps, family, 12.0 * fscale, 500))
                });
                let n = rows.len().max(1) as f32;
                ((text_w.ceil() + 76.0).clamp(200.0, 340.0), 16.0 + n * 48.0)
            }
            BarPop::SysMon => {
                let n = if self.sysmon_show_hidden {
                    self.config.sysmon_hidden.len().clamp(1, 6)
                } else {
                    self.sysmon_rows.len().clamp(3, 6)
                } as f32;
                (460.0, 150.0 + 26.0 + n * 32.0 + 14.0)
            }
        };
        let prad = 24.0;
        let tx = (pill.x + pill.w * 0.5 - pw * 0.5)
            .min(bar.x + bar.w - pw - 2.0)
            .max(bar.x + 2.0);
        let ty = bar.y + bar.h + 6.0;
        let e = t.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let x = lerp(pill.x, tx);
        let y = lerp(pill.y, ty);
        let w = lerp(pill.w, pw);
        let h = lerp(pill.h, ph);
        let rad = lerp(pill.h * 0.5, prad);
        let g = ((h - pill.h) / 40.0).clamp(0.0, 1.0);
        let glass_op = g * g * (3.0 - 2.0 * g);
        self.pop_rect = Some(RectF { x, y, w, h });

        self.sync_panel(1, Some((x, y, w, h, rad)), glass_op);
        let clipped = r.push_frame_clip();
        let art_op = if self.config.ambient_glow && self.media.has_session {
            0.58
        } else {
            0.0
        };
        let art = if art_op > 0.0 { self.art.as_ref() } else { None };
        if glass_op > 0.005 {
            let fading = glass_op < 0.995;
            if fading {
                r.push_opacity_layer_in(glass_op, (x - 12.0, y - 8.0, w + 24.0, h + 26.0));
            }
            r.draw_liquid_capsule(
                x,
                y,
                w,
                h,
                rad,
                &self.config.glass_preset,
                self.config.glass_opacity,
                self.config.specular_intensity,
                self.config.shadow_intensity,
                false,
                art,
                art_op,
            );
            if fading {
                r.pop_layer();
            }
        }
        let ca = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
        if ca > 0.01 {
            r.push_rect_clip(x, y, w, h);
            let rc = RectF { x, y, w, h };
            let live = ca > 0.5;
            match kind {
                BarPop::Trash => self.draw_pop_trash(r, rc, family, fscale, crisp, accent, ca, lang, live),
                BarPop::Kbd => self.draw_pop_kbd(r, rc, family, fscale, crisp, accent, ca, lang, live),
                BarPop::Wifi => self.draw_pop_wifi(r, rc, family, fscale, crisp, accent, ca, lang, live),
                BarPop::Bluetooth => self.draw_pop_bt(r, rc, family, fscale, crisp, accent, ca, lang, live),
                BarPop::SysMon => self.draw_pop_sysmon(r, rc, family, fscale, crisp, accent, ca, lang, live),
                BarPop::Tray => self.draw_pop_tray(r, rc, family, fscale, crisp, ca, lang, live),
                BarPop::Privacy => self.draw_pop_privacy(r, rc, family, fscale, crisp, ca, lang),
                BarPop::Update => self.draw_pop_update(r, rc, family, fscale, crisp, accent, ca, lang, live),
            }
            r.pop_rect_clip();
        }
        if clipped {
            r.pop_rect_clip();
        }
        let area = union_rectf(
            RectF {
                x: x - 14.0,
                y: y - 10.0,
                w: w + 28.0,
                h: h + 30.0,
            },
            pill,
        );
        self.pop_last_area = Some(match self.pop_last_area {
            Some(prev) if self.pop_tail > 0 => union_rectf(prev, area),
            _ => area,
        });
        self.pop_tail = 3;
        self.pop_last_area
    }

    #[allow(clippy::too_many_arguments)]
    fn pop_header(
        &self,
        r: &mut NativeRenderer,
        rc: RectF,
        title: &str,
        sub: &str,
        family: &str,
        fscale: f32,
        crisp: bool,
        ca: f32,
    ) {
        let pad = 18.0;
        r.draw_text(
            title,
            rc.x + pad,
            rc.y + 12.0,
            rc.w - pad * 2.0 - 40.0,
            24.0,
            family,
            15.0 * fscale,
            700,
            Rgba::new(1.0, 1.0, 1.0, 0.98 * ca),
            TextAlign::Left,
            crisp,
        );
        r.draw_text(
            sub,
            rc.x + pad,
            rc.y + 36.0,
            rc.w - pad * 2.0 - 40.0,
            18.0,
            family,
            11.5 * fscale,
            500,
            Rgba::new(1.0, 1.0, 1.0, 0.62 * ca),
            TextAlign::Left,
            crisp,
        );
    }

    /// Round glass button at the top-right of a popup; registers `action` when live.
    #[allow(clippy::too_many_arguments)]
    fn pop_corner_btn(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        slot: f32,
        accent: Rgba,
        live: bool,
        action: WidgetAction,
    ) -> (f32, f32) {
        let br = 13.0;
        let c = (rc.x + rc.w - 18.0 - br - slot * (br * 2.0 + 6.0), rc.y + 26.0);
        let rect = RectF {
            x: c.0 - br,
            y: c.1 - br,
            w: br * 2.0,
            h: br * 2.0,
        };
        let hov = self.hover_at(rect);
        r.draw_glass_circle_btn(c.0, c.1, br, hov, false, false, accent);
        if live {
            self.widgets.push(HitItem { rect, action });
        }
        c
    }

    /// Full-width glass button at the bottom of a popup.
    #[allow(clippy::too_many_arguments)]
    fn pop_bottom_btn(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        label: &str,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        live: bool,
        action: WidgetAction,
    ) {
        let pad = 14.0;
        let btn = RectF {
            x: rc.x + pad,
            y: rc.y + rc.h - 14.0 - 32.0,
            w: rc.w - pad * 2.0,
            h: 32.0,
        };
        let hov = self.hover_at(btn);
        r.draw_glass_pill_btn(btn.x, btn.y, btn.w, btn.h, 16.0, hov, false, accent);
        // Gear
        let gx = btn.x + 18.0;
        let gy = btn.y + btn.h * 0.5;
        let col = r.ink(Rgba::new(1.0, 1.0, 1.0, 0.9 * ca));
        r.draw_circle(gx, gy, 3.6, 1.5, col);
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            r.draw_line(gx + 4.6 * a.cos(), gy + 4.6 * a.sin(), gx + 6.6 * a.cos(), gy + 6.6 * a.sin(), 1.8, col);
        }
        r.draw_text(label, btn.x, btn.y, btn.w, btn.h, family, 12.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.95 * ca), TextAlign::Center, crisp);
        if live {
            self.widgets.push(HitItem { rect: btn, action });
        }
    }

    /// What the Cam/Mic popup lists, the ones in use: (camera, device, apps).
    fn privacy_rows(&self, lang: Lang) -> Vec<(bool, String, String)> {
        let (cam, mic, unknown) = match lang {
            Lang::Vi => ("Camera", "Micro", "Không rõ ứng dụng"),
            Lang::Zh => ("摄像头", "麦克风", "未知应用"),
            Lang::En => ("Camera", "Microphone", "Unknown app"),
        };
        [(true, &self.stats.camera_use, cam), (false, &self.stats.mic_use, mic)]
            .into_iter()
            .filter(|(_, u, _)| u.active)
            .map(|(is_cam, u, kind)| {
                let name = if u.device.is_empty() { kind.to_string() } else { ellipsize_chars(&u.device, 32) };
                let apps = if u.apps.is_empty() { unknown.to_string() } else { ellipsize_chars(&u.apps.join(", "), 36) };
                (is_cam, name, apps)
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_privacy(&self, r: &mut NativeRenderer, rc: RectF, family: &str, fscale: f32, crisp: bool, ca: f32, lang: Lang) {
        let mut y = rc.y + 10.0;
        for (is_cam, name, apps) in self.privacy_rows(lang) {
            let row = RectF { x: rc.x + 10.0, y, w: rc.w - 20.0, h: 44.0 };
            r.fill_rounded_rect(row.x, row.y, row.w, row.h, 13.0, Rgba::new(1.0, 1.0, 1.0, 0.07 * ca));
            let col = if is_cam { Rgba::u8(34, 197, 94, 1.0) } else { Rgba::u8(251, 146, 60, 1.0) };
            let (icx, mid) = (row.x + 20.0, row.y + row.h * 0.5);
            r.fill_circle(icx, mid, 13.0, col.with_alpha(ca));
            let ink = Rgba::new(1.0, 1.0, 1.0, ca);
            if is_cam {
                draw_camera_icon(r, icx, mid, ink, col.with_alpha(ca));
            } else {
                draw_mic_icon(r, icx, mid, false, ink);
            }
            let tx = row.x + 42.0;
            let tw = row.x + row.w - 10.0 - tx;
            r.draw_text(&name, tx, row.y + 4.0, tw, 19.0, family, 13.5 * fscale, 700, Rgba::new(1.0, 1.0, 1.0, 0.96 * ca), TextAlign::Left, crisp);
            r.draw_text(&apps, tx, row.y + 22.0, tw, 17.0, family, 12.0 * fscale, 500, Rgba::new(1.0, 1.0, 1.0, 0.70 * ca), TextAlign::Left, crisp);
            y += 48.0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_update(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let Some(offer) = self.update_offer().cloned() else { return };
        let mine = crate::update::MINE;
        let v = &offer.version;
        let failed = offer.step == Step::Failed;
        let (title, sub) = match (failed, lang) {
            (true, Lang::Vi) => ("Chưa cập nhật được".to_string(), format!("Bản {mine} vẫn chạy bình thường")),
            (true, Lang::Zh) => ("更新失败".to_string(), format!("{mine} 仍可正常使用")),
            (true, Lang::En) => ("Update failed".to_string(), format!("Version {mine} still works as before")),
            (false, Lang::Vi) => (format!("Có bản {v}"), format!("Đang dùng {mine}")),
            (false, Lang::Zh) => (format!("新版本 {v}"), format!("当前版本 {mine}")),
            (false, Lang::En) => (format!("Version {v} is out"), format!("You have {mine}")),
        };
        let mb = format!("{:.1} MB", offer.size as f64 / (1024.0 * 1024.0));
        let sub = match lang {
            _ if failed || offer.size == 0 => sub,
            Lang::Vi => format!("{sub} · tải {}", mb.replace('.', ",")),
            Lang::Zh => format!("{sub} · 下载 {mb}"),
            Lang::En => format!("{sub} · {mb} to download"),
        };
        let (news, now, retry, skip, later) = match lang {
            Lang::Vi => ("Xem có gì mới", "Cập nhật ngay", "Thử lại", "Bỏ qua bản này", "Để sau"),
            Lang::Zh => ("查看更新内容", "立即更新", "重试", "跳过此版本", "以后再说"),
            Lang::En => ("What is new", "Update now", "Try again", "Skip this version", "Later"),
        };
        self.pop_header(r, rc, &title, &sub, family, fscale, crisp, ca);
        let pad = 18.0;
        let w = rc.w - pad * 2.0;
        let mut y = rc.y + 64.0;
        if !failed {
            let tw = r.measure_text_width(news, family, 12.0 * fscale, 600).ceil();
            let link = RectF { x: rc.x + pad, y: rc.y + 57.0, w: tw + 18.0, h: 20.0 };
            let col = r.ink(Rgba::new(1.0, 1.0, 1.0, if self.hover_at(link) { 1.0 } else { 0.86 } * ca));
            r.draw_text(news, link.x, link.y, tw + 4.0, link.h, family, 12.0 * fscale, 600, col, TextAlign::Left, crisp);
            // An arrow out of the app
            let (ax, ay) = (link.x + tw + 7.0, link.y + 13.5);
            r.draw_line(ax, ay, ax + 6.5, ay - 6.5, 1.4, col);
            r.draw_polyline(&[(ax + 1.5, ay - 6.5), (ax + 6.5, ay - 6.5), (ax + 6.5, ay - 1.5)], 1.4, col);
            if live {
                self.widgets.push(HitItem { rect: link, action: WidgetAction::Update(UpdateAct::Page) });
            }
            y = rc.y + 86.0;
        }
        let btn = RectF { x: rc.x + pad, y, w, h: 36.0 };
        let fill = accent.with_alpha(if self.hover_at(btn) { 0.86 } else { 1.0 } * ca);
        r.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 18.0, fill);
        let label = if failed { retry } else { now };
        let ink = ink_on(accent).with_alpha(ca);
        r.draw_text(label, btn.x, btn.y, btn.w, btn.h, family, 13.0 * fscale, 700, ink, TextAlign::Center, crisp);
        if live {
            self.widgets.push(HitItem { rect: btn, action: WidgetAction::Update(UpdateAct::Now) });
        }
        if failed {
            return;
        }
        let half = (w - 8.0) * 0.5;
        for (i, (label, act)) in [(skip, UpdateAct::Skip), (later, UpdateAct::Later)].into_iter().enumerate() {
            let b = RectF { x: rc.x + pad + i as f32 * (half + 8.0), y: y + 44.0, w: half, h: 32.0 };
            r.draw_glass_pill_btn(b.x, b.y, b.w, b.h, 16.0, self.hover_at(b), false, accent);
            let col = Rgba::new(1.0, 1.0, 1.0, 0.95 * ca);
            r.draw_text(label, b.x, b.y, b.w, b.h, family, 12.0 * fscale, 600, col, TextAlign::Center, crisp);
            if live {
                self.widgets.push(HitItem { rect: b, action: WidgetAction::Update(act) });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_trash(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let n = self.bar_data.bin_items;
        let size = fmt_bytes(self.bar_data.bin_bytes);
        let (title, items, size_lbl, open, empty, confirm) = match lang {
            Lang::Vi => ("Thùng rác", format!("{n} mục"), format!("Dung lượng: {size}"), "Mở thùng rác", "Dọn sạch", "Xóa vĩnh viễn?"),
            Lang::Zh => ("回收站", format!("{n} 个项目"), format!("占用空间：{size}"), "打开回收站", "清空", "确认清空？"),
            Lang::En => (
                "Recycle Bin",
                format!("{n} item{}", if n == 1 { "" } else { "s" }),
                format!("Size: {size}"),
                "Open Bin",
                "Empty Bin",
                "Delete all?",
            ),
        };
        // Left: what is in the bin. Right: Open / Empty stacked.
        let pad = 18.0;
        let col_w = 124.0;
        let info_w = rc.w - pad * 2.0 - col_w - 12.0;
        let dim = Rgba::new(1.0, 1.0, 1.0, 0.62 * ca);
        r.draw_text(title, rc.x + pad, rc.y + 22.0, info_w, 20.0, family, 14.0 * fscale, 700, dim, TextAlign::Left, crisp);
        r.draw_text(&items, rc.x + pad, rc.y + 44.0, info_w, 36.0, family, 26.0 * fscale, 700, Rgba::new(1.0, 1.0, 1.0, 0.98 * ca), TextAlign::Left, crisp);
        r.draw_text(&size_lbl, rc.x + pad, rc.y + 82.0, info_w, 20.0, family, 13.0 * fscale, 500, Rgba::new(1.0, 1.0, 1.0, 0.70 * ca), TextAlign::Left, crisp);

        let btn = RectF {
            x: rc.x + rc.w - pad - col_w,
            y: rc.y + 30.0,
            w: col_w,
            h: 32.0,
        };
        let hov = self.hover_at(btn);
        r.draw_glass_pill_btn(btn.x, btn.y, btn.w, btn.h, 16.0, hov, false, accent);
        r.draw_text(open, btn.x, btn.y, btn.w, btn.h, family, 12.5 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.95 * ca), TextAlign::Center, crisp);
        if live {
            self.widgets.push(HitItem {
                rect: btn,
                action: WidgetAction::OpenRecycleBin,
            });
        }
        // Empty: the first click arms it (turns red), the second within 3 s empties the bin.
        let eb = RectF { y: btn.y + btn.h + 8.0, ..btn };
        let can_empty = n > 0 || self.bar_data.bin_bytes > 0;
        let armed = can_empty && self.bin_empty_confirm.is_some_and(|at| at.elapsed() < BIN_CONFIRM);
        let ehov = can_empty && self.hover_at(eb);
        r.draw_glass_pill_btn(eb.x, eb.y, eb.w, eb.h, 16.0, ehov, false, accent);
        if armed {
            r.fill_rounded_rect(eb.x, eb.y, eb.w, eb.h, 16.0, Rgba::u8(239, 68, 68, 0.92 * ca));
        }
        r.draw_text(
            if armed { confirm } else { empty },
            eb.x,
            eb.y,
            eb.w,
            eb.h,
            family,
            12.5 * fscale,
            600,
            Rgba::new(1.0, 1.0, 1.0, if can_empty { 0.95 } else { 0.38 } * ca),
            TextAlign::Center,
            crisp,
        );
        if live && can_empty {
            self.widgets.push(HitItem {
                rect: eb,
                action: WidgetAction::EmptyRecycleBin,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_wifi(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let nets = self.bar_data.wifi_nets.clone();
        let scanning = self.bar_data.wifi_scanning;
        let sub = match (&self.bar_data.wifi_ssid, lang) {
            (Some(s), Lang::Vi) => format!("Đã kết nối: {s}"),
            (Some(s), Lang::Zh) => format!("已连接：{s}"),
            (Some(s), Lang::En) => format!("Connected to {s}"),
            (None, Lang::Vi) => "Chưa kết nối".to_string(),
            (None, Lang::Zh) => "未连接".to_string(),
            (None, Lang::En) => "Not connected".to_string(),
        };
        self.pop_header(r, rc, "Wi-Fi", &sub, family, fscale, crisp, ca);
        let settings_lbl = match lang {
            Lang::Vi => "Cài đặt Wi-Fi",
            Lang::Zh => "Wi-Fi 设置",
            Lang::En => "Wi-Fi settings",
        };
        self.pop_bottom_btn(r, rc, settings_lbl, family, fscale, crisp, accent, ca, live, WidgetAction::OpenWifiSettings);
        let c = self.pop_corner_btn(r, rc, 0.0, accent, live, WidgetAction::WifiRescan);
        // Rescan icon: a 300° arc with an arrow head; it spins while a scan is running.
        let spin = if scanning {
            (anim_clock_secs() * 6.0) % std::f32::consts::TAU
        } else {
            0.0
        };
        let col = r.ink(Rgba::new(1.0, 1.0, 1.0, 0.92 * ca));
        let rr = 5.5;
        let a0 = spin - 0.35;
        let pts: Vec<(f32, f32)> = (0..=24)
            .map(|i| {
                let a = a0 + 5.2 * (i as f32 / 24.0);
                (c.0 + rr * a.cos(), c.1 + rr * a.sin())
            })
            .collect();
        r.draw_polyline(&pts, 1.7, col);
        let end_a = a0 + 5.2;
        let ex = c.0 + rr * end_a.cos();
        let ey = c.1 + rr * end_a.sin();
        let tang = end_a + std::f32::consts::FRAC_PI_2;
        r.fill_triangle(
            (ex + 3.0 * tang.cos(), ey + 3.0 * tang.sin()),
            (ex + 2.6 * end_a.cos(), ey + 2.6 * end_a.sin()),
            (ex - 2.6 * end_a.cos(), ey - 2.6 * end_a.sin()),
            col,
        );

        let pad = 12.0;
        let top = rc.y + 62.0;
        let row_h = 34.0;
        if nets.is_empty() {
            let msg = match (scanning, lang) {
                (true, Lang::Vi) => "Đang quét…",
                (true, Lang::Zh) => "正在扫描…",
                (true, Lang::En) => "Scanning…",
                (false, Lang::Vi) => "Không thấy mạng Wi-Fi nào",
                (false, Lang::Zh) => "未发现 Wi-Fi 网络",
                (false, Lang::En) => "No Wi-Fi networks found",
            };
            r.draw_text(
                msg,
                rc.x + 18.0,
                top,
                rc.w - 36.0,
                row_h,
                family,
                12.0 * fscale,
                500,
                Rgba::new(1.0, 1.0, 1.0, 0.62 * ca),
                TextAlign::Left,
                crisp,
            );
            return;
        }
        let (connected_lbl, connecting_lbl, failed_lbl, pw_hint, join_lbl) = match lang {
            Lang::Vi => ("Đã kết nối", "Đang kết nối…", "Không kết nối được", "Mật khẩu", "Kết nối"),
            Lang::Zh => ("已连接", "正在连接…", "无法连接", "密码", "连接"),
            Lang::En => ("Connected", "Connecting…", "Couldn't connect", "Password", "Connect"),
        };
        let white = |a: f32| Rgba::new(1.0, 1.0, 1.0, a * ca);
        let mut ry = top;
        let (skip, count, _) = self.wifi_rows();
        for (i, n) in nets.iter().enumerate().skip(skip).take(count) {
            let row = RectF {
                x: rc.x + pad,
                y: ry,
                w: rc.w - pad * 2.0,
                h: row_h - 2.0,
            };
            ry += row_h;
            let hov = self.hover_at(row);
            if n.connected {
                r.fill_rounded_rect(row.x, row.y, row.w, row.h, 11.0, accent.with_alpha(0.22 * ca));
            } else if hov {
                r.fill_rounded_rect(row.x, row.y, row.w, row.h, 11.0, white(0.10));
            }
            let mid = row.y + row.h * 0.5;
            draw_wifi_icon(r, row.x + 18.0, mid + 7.0, 1.0, wifi_bars(n.signal), white(0.95), white(0.25));
            let mut right = row.x + row.w - 10.0;
            let status = if self.bar_data.wifi_connecting.as_deref() == Some(n.ssid.as_str()) {
                Some((connecting_lbl, white(0.85)))
            } else if self.bar_data.wifi_failed.as_deref() == Some(n.ssid.as_str()) {
                Some((failed_lbl, Rgba::u8(248, 113, 113, ca)))
            } else if n.connected {
                Some((connected_lbl, white(0.85)))
            } else {
                None
            };
            if let Some((lbl, col)) = status {
                let tw = r.measure_text_width(lbl, family, 10.5 * fscale, 600) + 2.0;
                right -= tw;
                r.draw_text(lbl, right, row.y, tw, row.h, family, 10.5 * fscale, 600, col, TextAlign::Left, crisp);
                right -= 8.0;
            }
            if n.secured {
                draw_lock_icon(r, right - 6.0, mid - 2.0, white(0.55));
                right -= 16.0;
            }
            let tx = row.x + 36.0;
            r.draw_text(
                &n.ssid,
                tx,
                row.y,
                (right - tx - 4.0).max(10.0),
                row.h,
                family,
                12.5 * fscale,
                if n.connected { 700 } else { 600 },
                white(0.95),
                TextAlign::Left,
                crisp,
            );
            if live {
                self.widgets.push(HitItem {
                    rect: row,
                    action: WidgetAction::WifiRow(i),
                });
            }
            // Password entry under a new secured network
            if self.wifi_pw_for.as_deref() == Some(n.ssid.as_str()) {
                let prow = RectF { x: row.x + 4.0, y: ry + 2.0, w: row.w - 8.0, h: 34.0 };
                ry += 46.0;
                let jw = (r.measure_text_width(join_lbl, family, 12.0 * fscale, 600) + 26.0).ceil();
                let field = RectF { x: prow.x, y: prow.y, w: prow.w - jw - 8.0, h: prow.h };
                let fr = field.h * 0.5;
                r.fill_rounded_rect(field.x, field.y, field.w, field.h, fr, white(if self.wifi_pw_focused { 0.13 } else { 0.08 }));
                let stroke = if self.wifi_pw_focused { accent.with_alpha(0.85 * ca) } else { white(0.16) };
                r.draw_rounded_rect(field.x + 0.5, field.y + 0.5, field.w - 1.0, field.h - 1.0, fr, 1.0, stroke);
                let eye_c = (field.x + field.w - 17.0, field.y + field.h * 0.5);
                let ftx = field.x + 14.0;
                let ftw = eye_c.0 - 12.0 - ftx;
                let sz = 12.5 * fscale;
                if self.wifi_pw.is_empty() {
                    r.draw_text(pw_hint, ftx, field.y, ftw, field.h, family, sz, 500, white(0.42), TextAlign::Left, crisp);
                }
                let shown: String = if self.wifi_pw_show {
                    self.wifi_pw.clone()
                } else {
                    "•".repeat(self.wifi_pw.chars().count())
                };
                let mut vis: &str = &shown;
                let mut vw = r.measure_text_width(vis, family, sz, 500);
                while vw > ftw - 4.0 && !vis.is_empty() {
                    let cut = vis.char_indices().nth(1).map_or(vis.len(), |(k, _)| k);
                    vis = &vis[cut..];
                    vw = r.measure_text_width(vis, family, sz, 500);
                }
                if !vis.is_empty() {
                    r.draw_text(vis, ftx, field.y, ftw, field.h, family, sz, 500, white(0.95), TextAlign::Left, crisp);
                }
                if self.wifi_pw_focused {
                    let cx = ftx + vw + 1.5;
                    r.draw_line(cx, field.y + 9.0, cx, field.y + field.h - 9.0, 1.5, accent.with_alpha(ca));
                }
                let eye_rect = RectF { x: eye_c.0 - 11.0, y: eye_c.1 - 11.0, w: 22.0, h: 22.0 };
                if self.hover_at(eye_rect) {
                    r.fill_circle(eye_c.0, eye_c.1, 10.5, white(0.14));
                }
                draw_eye_icon(r, eye_c.0, eye_c.1, !self.wifi_pw_show, white(0.8));
                let ok = self.wifi_pw.chars().count() >= 8;
                let jb = RectF { x: field.x + field.w + 8.0, y: prow.y, w: jw, h: prow.h };
                let jh = self.hover_at(jb);
                if ok {
                    r.fill_rounded_rect(jb.x, jb.y, jb.w, jb.h, jb.h * 0.5, accent.with_alpha((if jh { 1.0 } else { 0.88 }) * ca));
                } else {
                    r.fill_rounded_rect(jb.x, jb.y, jb.w, jb.h, jb.h * 0.5, white(0.10));
                }
                r.draw_text(join_lbl, jb.x, jb.y, jb.w, jb.h, family, 12.0 * fscale, 600, white(if ok { 1.0 } else { 0.45 }), TextAlign::Center, crisp);
                if live {
                    self.widgets.push(HitItem { rect: field, action: WidgetAction::WifiPwFocus });
                    self.widgets.push(HitItem { rect: eye_rect, action: WidgetAction::WifiPwShow });
                    self.widgets.push(HitItem { rect: jb, action: WidgetAction::WifiPwConnect });
                }
            }
        }

        // Right-click menu of a saved / connected network
        if let Some((ssid, mx0, my0)) = self.wifi_menu.clone() {
            let items = self.wifi_menu_items();
            let auto_on = self
                .bar_data
                .wifi_nets
                .iter()
                .find(|n| n.ssid == ssid)
                .and_then(|n| n.auto_connect)
                .unwrap_or(false);
            let mw = 210.0;
            let ih = 30.0;
            let mh = items.len() as f32 * ih + 8.0;
            let x0 = (rc.x + mx0).min(rc.x + rc.w - mw - 6.0).max(rc.x + 6.0);
            let y0 = (rc.y + my0).min(rc.y + rc.h - mh - 6.0).max(rc.y + 6.0);
            r.fill_rounded_rect(x0, y0, mw, mh, 12.0, Rgba::new(0.08, 0.08, 0.10, 0.94 * ca));
            r.draw_rounded_rect(x0 + 0.5, y0 + 0.5, mw - 1.0, mh - 1.0, 12.0, 1.0, white(0.14));
            for (k, item) in items.iter().enumerate() {
                let ir = RectF { x: x0 + 4.0, y: y0 + 4.0 + ih * k as f32, w: mw - 8.0, h: ih };
                if self.hover_at(ir) {
                    r.fill_rounded_rect(ir.x, ir.y, ir.w, ir.h, 8.0, white(0.12));
                }
                let lbl = wifi_menu_label(*item, lang);
                let col = if *item == WIFI_MENU_FORGET { Rgba::u8(252, 165, 165, ca) } else { white(0.95) };
                r.draw_text(lbl, ir.x + 12.0, ir.y, ir.w - 60.0, ir.h, family, 12.0 * fscale, 500, col, TextAlign::Left, crisp);
                if *item == WIFI_MENU_AUTO {
                    // Switch
                    let sw = RectF { x: ir.x + ir.w - 40.0, y: ir.y + 7.5, w: 30.0, h: 15.0 };
                    let track = if auto_on { accent.with_alpha(0.95 * ca) } else { white(0.22) };
                    r.fill_rounded_rect(sw.x, sw.y, sw.w, sw.h, 7.5, track);
                    let kx = if auto_on { sw.x + sw.w - 7.5 } else { sw.x + 7.5 };
                    r.fill_circle(kx, sw.y + 7.5, 5.8, white(1.0));
                }
                if live {
                    self.widgets.push(HitItem { rect: ir, action: WidgetAction::WifiMenu(*item) });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_bt(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let devs = self.bar_data.bt_devices.clone();
        let radio = self.bar_data.bt_radio_on;
        let n = devs.len();
        let pending = self.bt_pending.map(|p| p.0);
        let sub = match (pending, radio, lang) {
            (Some(true), _, Lang::Vi) => "Đang bật…".to_string(),
            (Some(true), _, Lang::Zh) => "正在打开…".to_string(),
            (Some(true), _, Lang::En) => "Turning on…".to_string(),
            (Some(false), _, Lang::Vi) => "Đang tắt…".to_string(),
            (Some(false), _, Lang::Zh) => "正在关闭…".to_string(),
            (Some(false), _, Lang::En) => "Turning off…".to_string(),
            (None, r, l) => match (r, l) {
            (Some(false), Lang::Vi) => "Bluetooth đang tắt".to_string(),
            (Some(false), Lang::Zh) => "蓝牙已关闭".to_string(),
            (Some(false), Lang::En) => "Bluetooth is off".to_string(),
            (_, Lang::Vi) => format!("{n} thiết bị đang kết nối"),
            (_, Lang::Zh) => format!("已连接 {n} 个设备"),
            (_, Lang::En) => format!("{n} device{} connected", if n == 1 { "" } else { "s" }),
            },
        };
        self.pop_header(r, rc, "Bluetooth", &sub, family, fscale, crisp, ca);
        // On / off switch, like the one in Windows' Bluetooth settings.
        if radio.is_some() {
            let on = self.bt_shown_on();
            let sw = RectF {
                x: rc.x + rc.w - 18.0 - 40.0,
                y: rc.y + 19.0,
                w: 40.0,
                h: 22.0,
            };
            let hov = self.hover_at(sw);
            let track = if on {
                accent.with_alpha((if hov { 1.0 } else { 0.9 }) * ca)
            } else {
                Rgba::new(1.0, 1.0, 1.0, (if hov { 0.3 } else { 0.22 }) * ca)
            };
            r.fill_rounded_rect(sw.x, sw.y, sw.w, sw.h, 11.0, track);
            let knob_x = if on { sw.x + sw.w - 11.0 } else { sw.x + 11.0 };
            r.fill_circle(knob_x, sw.y + 11.0, 8.0, Rgba::new(1.0, 1.0, 1.0, 0.98 * ca));
            if live {
                let hit = RectF { x: sw.x - 4.0, y: sw.y - 6.0, w: sw.w + 8.0, h: sw.h + 12.0 };
                self.widgets.push(HitItem { rect: hit, action: WidgetAction::ToggleBt });
            }
        }
        let settings_lbl = match lang {
            Lang::Vi => "Cài đặt Bluetooth",
            Lang::Zh => "蓝牙设置",
            Lang::En => "Bluetooth settings",
        };
        self.pop_bottom_btn(r, rc, settings_lbl, family, fscale, crisp, accent, ca, live, WidgetAction::OpenBtSettings);
        let pad = 12.0;
        let top = rc.y + 62.0;
        let row_h = 42.0;
        if devs.is_empty() {
            let msg = match (radio, lang) {
                (Some(false), Lang::Vi) => "Bật Bluetooth để kết nối thiết bị",
                (Some(false), Lang::Zh) => "打开蓝牙以连接设备",
                (Some(false), Lang::En) => "Turn Bluetooth on to connect devices",
                (_, Lang::Vi) => "Không có thiết bị nào đang kết nối",
                (_, Lang::Zh) => "没有已连接的设备",
                (_, Lang::En) => "No devices connected",
            };
            r.draw_text(
                msg,
                rc.x + 18.0,
                top,
                rc.w - 36.0,
                row_h,
                family,
                12.0 * fscale,
                500,
                Rgba::new(1.0, 1.0, 1.0, 0.62 * ca),
                TextAlign::Left,
                crisp,
            );
            return;
        }
        let n_rows = self.bt_rows();
        for (i, d) in devs.iter().take(n_rows).enumerate() {
            let row = RectF {
                x: rc.x + pad,
                y: top + row_h * i as f32,
                w: rc.w - pad * 2.0,
                h: row_h - 4.0,
            };
            r.fill_rounded_rect(row.x, row.y, row.w, row.h, 13.0, Rgba::new(1.0, 1.0, 1.0, 0.07 * ca));
            let mid = row.y + row.h * 0.5;
            let icx = row.x + 20.0;
            r.fill_circle(icx, mid, 13.0, accent.with_alpha(0.85 * ca));
            draw_bt_icon(r, icx, mid, 0.85, Rgba::new(1.0, 1.0, 1.0, ca));
            let mut right = row.x + row.w - 10.0;
            if let Some(percent) = d.battery {
                let bat = Battery { percent, plugged: false, held: false, saver: false };
                let txt = format!("{percent}%");
                let tw = r.measure_text_width(&txt, family, 12.0 * fscale, 600) + 2.0;
                right -= tw;
                r.draw_text(
                    &txt,
                    right,
                    row.y,
                    tw,
                    row.h,
                    family,
                    12.0 * fscale,
                    600,
                    bat.color().with_alpha(ca),
                    TextAlign::Left,
                    crisp,
                );
                right -= 26.0;
                if ca > 0.9 {
                    draw_battery_icon(r, right, mid, 1.0, bat);
                }
                right -= 6.0;
            }
            let tx = row.x + 42.0;
            r.draw_text(
                &d.name,
                tx,
                row.y,
                (right - tx - 4.0).max(10.0),
                row.h,
                family,
                12.5 * fscale,
                600,
                Rgba::new(1.0, 1.0, 1.0, 0.96 * ca),
                TextAlign::Left,
                crisp,
            );
        }
    }

    /// Keyboard language popup: the installed input languages (the one in use marked), a click
    /// switches the window in front to it; the keyboard settings below.
    #[allow(clippy::too_many_arguments)]
    fn draw_pop_kbd(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let (title, sub, more) = match lang {
            Lang::Vi => ("Ngôn ngữ bàn phím", "Nhấn Win + Space để chuyển nhanh", "Cài đặt bàn phím"),
            Lang::Zh => ("键盘语言", "按 Win + 空格键 快速切换", "更多键盘设置"),
            Lang::En => ("Keyboard Language", "Win + Space to switch", "More keyboard settings"),
        };
        self.pop_header(r, rc, title, sub, family, fscale, crisp, ca);
        self.pop_bottom_btn(r, rc, more, family, fscale, crisp, accent, ca, live, WidgetAction::OpenKbdSettings);
        let pad = 12.0;
        let top = rc.y + 62.0;
        let row_h = 46.0;
        let rows = self.kbd_layouts.clone();
        // What fits once open: by the height of the moment the last row waited for the very end.
        let max_rows = ((self.pop_max_h - 62.0 - 8.0 - 32.0 - 14.0) / row_h).floor().max(1.0) as usize;
        for (i, k) in rows.iter().take(max_rows).enumerate() {
            let row = RectF {
                x: rc.x + pad,
                y: top + row_h * i as f32,
                w: rc.w - pad * 2.0,
                h: row_h - 4.0,
            };
            if row.y >= rc.y + rc.h {
                break; // not uncovered yet
            }
            let on = k.id == self.kbd_current;
            let hov = live && self.hover_at(row);
            let bg = if on {
                accent.with_alpha(0.30 * ca)
            } else if hov {
                Rgba::new(1.0, 1.0, 1.0, 0.13 * ca)
            } else {
                Rgba::new(1.0, 1.0, 1.0, 0.07 * ca)
            };
            r.fill_rounded_rect(row.x, row.y, row.w, row.h, 13.0, bg);
            // Language code badge
            let bw = 44.0;
            let badge = RectF { x: row.x + 8.0, y: row.y + 8.0, w: bw, h: row.h - 16.0 };
            let badge_col = if on { accent.with_alpha(0.9 * ca) } else { Rgba::new(1.0, 1.0, 1.0, 0.14 * ca) };
            r.fill_rounded_rect(badge.x, badge.y, badge.w, badge.h, 8.0, badge_col);
            r.draw_text(&k.abbr, badge.x, badge.y, badge.w, badge.h, family, 11.5 * fscale, 700, Rgba::new(1.0, 1.0, 1.0, ca), TextAlign::Center, crisp);
            let tx = badge.x + bw + 10.0;
            let tw = (row.x + row.w - tx - if on { 30.0 } else { 10.0 }).max(10.0);
            let name = if k.lang.is_empty() { k.abbr.as_str() } else { k.lang.as_str() };
            r.draw_text(name, tx, row.y + 4.0, tw, row.h * 0.5 - 2.0, family, 12.5 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.96 * ca), TextAlign::Left, crisp);
            r.draw_text(&k.layout, tx, row.y + row.h * 0.5, tw, row.h * 0.5 - 4.0, family, 11.0 * fscale, 500, Rgba::new(1.0, 1.0, 1.0, 0.62 * ca), TextAlign::Left, crisp);
            if on {
                // Check mark
                let cx = row.x + row.w - 18.0;
                let cy = row.y + row.h * 0.5;
                r.draw_polyline(&[(cx - 5.0, cy), (cx - 1.5, cy + 3.5), (cx + 5.0, cy - 4.0)], 2.0, r.ink(Rgba::new(1.0, 1.0, 1.0, 0.95 * ca)));
            }
            if live {
                self.widgets.push(HitItem { rect: row, action: WidgetAction::KbdSelect(k.id) });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pop_sysmon(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        accent: Rgba,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let s = self.bar_data.sysmon.clone();
        let title = match lang {
            Lang::Vi => "Giám sát hệ thống",
            Lang::Zh => "系统监视器",
            Lang::En => "System Monitor",
        };
        let pad = 16.0;
        // Header right: Trim RAM, then (when there are hidden apps) the Hidden toggle left of it.
        let trim_lbl = i18n::tr(lang).trim_ram;
        let trim_w = r.measure_text_width(trim_lbl, family, 11.0 * fscale, 600).ceil() + 24.0;
        let tb = RectF { x: rc.x + rc.w - pad - trim_w, y: rc.y + 12.0, w: trim_w, h: 24.0 };
        let thov = self.hover_at(tb);
        r.draw_glass_pill_btn(tb.x, tb.y, tb.w, tb.h, 12.0, thov, false, accent);
        r.draw_text(trim_lbl, tb.x, tb.y, tb.w, tb.h, family, 11.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.92 * ca), TextAlign::Center, crisp);
        if live {
            self.widgets.push(HitItem { rect: tb, action: WidgetAction::TrimRam });
        }
        let head_right = tb.x - 8.0;
        let title_w = r.measure_text_width(title, family, 15.0 * fscale, 700).ceil();
        // Current display, beside the title
        let (dw, dh, dscale) = self.display_info;
        let hz = self.hardware.detected_refresh_hz;
        let n_hidden_hdr = self.config.sysmon_hidden.len();
        let hidden_w = if n_hidden_hdr > 0 || self.sysmon_show_hidden { 96.0 } else { 0.0 };
        let disp_x = rc.x + pad + 2.0 + title_w + 12.0;
        let disp_room = head_right - hidden_w - disp_x - 6.0;
        let full = format!("{dw}×{dh} \u{00B7} {hz} Hz \u{00B7} {dscale}%");
        let short = format!("{dw}×{dh} \u{00B7} {hz} Hz");
        let disp = if r.measure_text_width(&full, family, 12.0 * fscale, 600) <= disp_room { full } else { short };
        r.draw_text(&disp, disp_x, rc.y + 12.0, disp_room.max(0.0), 24.0, family, 12.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.62 * ca), TextAlign::Left, crisp);
        r.draw_text(
            title,
            rc.x + pad + 2.0,
            rc.y + 12.0,
            rc.w - pad * 2.0,
            24.0,
            family,
            15.0 * fscale,
            700,
            Rgba::new(1.0, 1.0, 1.0, 0.98 * ca),
            TextAlign::Left,
            crisp,
        );
        // Five cards: value + sparkline
        let gap = 8.0;
        let cw = (rc.w - pad * 2.0 - gap * 4.0) / 5.0;
        let ch = 92.0;
        let cy = rc.y + 44.0;
        let ram_sub = format!("{:.1}/{:.0} GB", self.stats.ram_used_gb, self.stats.ram_total_gb);
        let net = s.net_rx_s + s.net_tx_s;
        let pct = |v: Option<f32>| v.map_or("—".to_string(), |v| format!("{:.0}%", v));
        type Card<'a> = (&'a str, String, String, &'a Vec<f32>, f32, Rgba);
        let cards: [Card; 5] = [
            ("CPU", format!("{}%", self.stats.cpu_percent), String::new(), &self.hist_cpu, 100.0, accent),
            ("RAM", format!("{}%", self.stats.ram_percent), ram_sub, &self.hist_ram, 100.0, Rgba::u8(167, 139, 250, 1.0)),
            ("GPU", pct(self.bar_data.gpu), String::new(), &self.hist_gpu, 100.0, Rgba::u8(52, 211, 153, 1.0)),
            (
                match lang {
                    Lang::Vi => "Ổ ĐĨA",
                    Lang::Zh => "磁盘",
                    Lang::En => "DISK",
                },
                pct(s.disk_active),
                fmt_rate(s.disk_bytes_s),
                &self.hist_disk,
                100.0,
                Rgba::u8(251, 191, 36, 1.0),
            ),
            (
                match lang {
                    Lang::Vi => "MẠNG",
                    Lang::Zh => "网络",
                    Lang::En => "NET",
                },
                fmt_rate(net),
                format!("↓{} ↑{}", fmt_rate_short(s.net_rx_s), fmt_rate_short(s.net_tx_s)),
                &self.hist_net,
                0.0,
                Rgba::u8(244, 114, 182, 1.0),
            ),
        ];
        for (i, (lbl, val, sub, hist, max, col)) in cards.iter().enumerate() {
            let x = rc.x + pad + (cw + gap) * i as f32;
            r.fill_rounded_rect(x, cy, cw, ch, 14.0, Rgba::new(1.0, 1.0, 1.0, 0.07 * ca));
            r.draw_text(
                lbl,
                x + 10.0,
                cy + 8.0,
                cw - 14.0,
                14.0,
                family,
                9.5 * fscale,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.55 * ca),
                TextAlign::Left,
                crisp,
            );
            r.draw_text(
                val,
                x + 10.0,
                cy + 22.0,
                cw - 14.0,
                22.0,
                family,
                15.0 * fscale,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98 * ca),
                TextAlign::Left,
                crisp,
            );
            if !sub.is_empty() {
                r.draw_text(
                    sub,
                    x + 10.0,
                    cy + 43.0,
                    cw - 14.0,
                    14.0,
                    family,
                    9.0 * fscale,
                    500,
                    Rgba::new(1.0, 1.0, 1.0, 0.55 * ca),
                    TextAlign::Left,
                    crisp,
                );
            }
            draw_sparkline(r, x + 8.0, cy + 60.0, cw - 16.0, 24.0, hist, *max, col.with_alpha(ca));
        }

        // Apps: busiest first, CPU + memory, end task (click twice)
        let ly = cy + ch + 12.0;
        let (apps_lbl, mem_lbl) = match lang {
            Lang::Vi => ("Ứng dụng", "Bộ nhớ"),
            Lang::Zh => ("应用", "内存"),
            Lang::En => ("Apps", "Memory"),
        };
        let col_x = rc.x + rc.w - pad - 58.0;
        let mem_x = col_x - 90.0;
        let cpu_x = mem_x - 64.0;
        let hdr = Rgba::new(1.0, 1.0, 1.0, 0.50 * ca);
        let show_hidden = self.sysmon_show_hidden;
        let (hidden_lbl, done_lbl, hidden_title) = match lang {
            Lang::Vi => ("Đã ẩn", "Xong", "Ứng dụng đã ẩn"),
            Lang::Zh => ("已隐藏", "完成", "已隐藏的应用"),
            Lang::En => ("Hidden", "Done", "Hidden apps"),
        };
        if show_hidden {
            r.draw_text(hidden_title, rc.x + pad + 4.0, ly, 200.0, 18.0, family, 10.5 * fscale, 700, hdr, TextAlign::Left, crisp);
        } else {
            r.draw_text(apps_lbl, rc.x + pad + 4.0, ly, 120.0, 18.0, family, 10.5 * fscale, 700, hdr, TextAlign::Left, crisp);
            r.draw_text("CPU", cpu_x, ly, 60.0, 18.0, family, 10.5 * fscale, 700, hdr, TextAlign::Right, crisp);
            r.draw_text(mem_lbl, mem_x, ly, 86.0, 18.0, family, 10.5 * fscale, 700, hdr, TextAlign::Right, crisp);
        }
        // "Hidden (n)" / "Done" next to the title
        let n_hidden = self.config.sysmon_hidden.len();
        if n_hidden > 0 || show_hidden {
            let lbl = if show_hidden { done_lbl.to_string() } else { format!("{hidden_lbl} {n_hidden}") };
            let tw = r.measure_text_width(&lbl, family, 11.0 * fscale, 600);
            let b = RectF { x: head_right - tw - 22.0, y: rc.y + 12.0, w: tw + 22.0, h: 24.0 };
            let bh = self.hover_at(b);
            r.draw_glass_pill_btn(b.x, b.y, b.w, b.h, 12.0, bh, show_hidden, accent);
            r.draw_text(&lbl, b.x, b.y, b.w, b.h, family, 11.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.92 * ca), TextAlign::Center, crisp);
            if live {
                self.widgets.push(HitItem { rect: b, action: WidgetAction::ToggleShowHidden });
            }
        }
        let row_h = 32.0;
        let top = ly + 22.0;
        let now = Instant::now();
        if self
            .pop_end_confirm
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at).as_secs_f32() > 3.0)
        {
            self.pop_end_confirm = None;
        }
        self.pop_apps_rect = Some(RectF {
            x: rc.x,
            y: top - 4.0,
            w: rc.w,
            h: row_h * 6.0 + 8.0,
        });
        let rows = self.sysmon_rows.clone();
        for a in &rows {
            if !self.app_icons.contains_key(&a.name) {
                let d = a.icon.as_ref().and_then(|b| r.decode_art(b));
                self.app_icons.insert(a.name.clone(), d);
            }
        }
        if show_hidden {
            let hidden = self.config.sysmon_hidden.clone();
            for (i, name) in hidden.iter().take(6).enumerate() {
                let row = RectF { x: rc.x + pad - 4.0, y: top + row_h * i as f32, w: rc.w - pad * 2.0 + 8.0, h: row_h - 2.0 };
                if self.hover_at(row) {
                    r.fill_rounded_rect(row.x, row.y, row.w, row.h, 11.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * ca));
                }
                let mid = row.y + row.h * 0.5;
                self.draw_app_avatar(r, name, row.x + 18.0, mid, ca, family, fscale, crisp);
                r.draw_text(name, row.x + 36.0, row.y, row.w - 90.0, row.h, family, 12.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.95 * ca), TextAlign::Left, crisp);
                let c = (col_x + 40.0, mid);
                let br = RectF { x: c.0 - 11.0, y: c.1 - 11.0, w: 22.0, h: 22.0 };
                if self.hover_at(br) {
                    r.fill_circle(c.0, c.1, 10.5, Rgba::new(1.0, 1.0, 1.0, 0.16 * ca));
                }
                draw_eye_icon(r, c.0, c.1, false, Rgba::new(1.0, 1.0, 1.0, 0.9 * ca));
                if live {
                    self.widgets.push(HitItem { rect: br, action: WidgetAction::UnhideApp(i) });
                }
            }
            return;
        }
        for (i, a) in rows.iter().take(6).enumerate() {
            let row = RectF {
                x: rc.x + pad - 4.0,
                y: top + row_h * i as f32,
                w: rc.w - pad * 2.0 + 8.0,
                h: row_h - 2.0,
            };
            let hov = self.hover_at(row);
            if hov {
                r.fill_rounded_rect(row.x, row.y, row.w, row.h, 11.0, Rgba::new(1.0, 1.0, 1.0, 0.08 * ca));
            }
            let mid = row.y + row.h * 0.5;
            self.draw_app_avatar(r, &a.name, row.x + 18.0, mid, ca, family, fscale, crisp);
            r.draw_text(
                &a.name,
                row.x + 36.0,
                row.y,
                (cpu_x - row.x - 40.0).max(20.0),
                row.h,
                family,
                12.0 * fscale,
                600,
                Rgba::new(1.0, 1.0, 1.0, 0.95 * ca),
                TextAlign::Left,
                crisp,
            );
            let cpu_col = if a.cpu >= 50.0 {
                Rgba::u8(248, 113, 113, ca)
            } else if a.cpu >= 20.0 {
                Rgba::u8(251, 191, 36, ca)
            } else {
                Rgba::new(1.0, 1.0, 1.0, 0.85 * ca)
            };
            r.draw_text(&format!("{:.1}%", a.cpu), cpu_x, row.y, 60.0, row.h, family, 12.0 * fscale, 600, cpu_col, TextAlign::Right, crisp);
            r.draw_text(&fmt_bytes(a.mem_bytes), mem_x, row.y, 86.0, row.h, family, 12.0 * fscale, 600, Rgba::new(1.0, 1.0, 1.0, 0.85 * ca), TextAlign::Right, crisp);
            // Hide from this list (shown on hover)
            let hc = (col_x + 14.0, mid);
            let hr = RectF { x: hc.0 - 11.0, y: hc.1 - 11.0, w: 22.0, h: 22.0 };
            if hov {
                if self.hover_at(hr) {
                    r.fill_circle(hc.0, hc.1, 10.5, Rgba::new(1.0, 1.0, 1.0, 0.16 * ca));
                }
                draw_eye_icon(r, hc.0, hc.1, true, Rgba::new(1.0, 1.0, 1.0, 0.85 * ca));
                if live {
                    self.widgets.push(HitItem { rect: hr, action: WidgetAction::HideApp(i) });
                }
            }
            // End task: the first click arms it (turns red), the second within 3 s ends the app.
            let xc = (col_x + 40.0, mid);
            let xr = RectF { x: xc.0 - 11.0, y: xc.1 - 11.0, w: 22.0, h: 22.0 };
            let armed = self.pop_end_confirm.as_ref().is_some_and(|(n, _)| *n == a.name);
            let xhov = self.hover_at(xr);
            if armed {
                r.fill_circle(xc.0, xc.1, 10.5, Rgba::u8(239, 68, 68, 0.95 * ca));
            } else if xhov {
                r.fill_circle(xc.0, xc.1, 10.5, Rgba::new(1.0, 1.0, 1.0, 0.16 * ca));
            }
            let xa = if armed || xhov { 0.98 } else { 0.55 };
            let xcol = r.ink(Rgba::new(1.0, 1.0, 1.0, xa * ca));
            r.draw_line(xc.0 - 3.5, xc.1 - 3.5, xc.0 + 3.5, xc.1 + 3.5, 1.6, xcol);
            r.draw_line(xc.0 + 3.5, xc.1 - 3.5, xc.0 - 3.5, xc.1 + 3.5, 1.6, xcol);
            if live {
                self.widgets.push(HitItem {
                    rect: xr,
                    action: WidgetAction::EndApp(i),
                });
            }
        }
        if rows.is_empty() {
            let msg = match lang {
                Lang::Vi => "Đang đo…",
                Lang::Zh => "正在测量…",
                Lang::En => "Measuring…",
            };
            r.draw_text(msg, rc.x + pad + 4.0, top, 200.0, row_h, family, 12.0 * fscale, 500, Rgba::new(1.0, 1.0, 1.0, 0.55 * ca), TextAlign::Left, crisp);
        }
    }

    /// Top Bar tray popup: every app's notification-area icon (click / right-click / double-click
    /// go to the app like on the taskbar), the hovered icon's tooltip at the bottom.
    #[allow(clippy::too_many_arguments)]
    fn draw_pop_tray(
        &mut self,
        r: &mut NativeRenderer,
        rc: RectF,
        family: &str,
        fscale: f32,
        crisp: bool,
        ca: f32,
        lang: Lang,
        live: bool,
    ) {
        let n = self.tray_items.len();
        let (title, sub, empty) = match lang {
            Lang::Vi => ("Biểu tượng ẩn", format!("{n} biểu tượng"), "Chưa có biểu tượng nào"),
            Lang::Zh => ("系统托盘", format!("{n} 个图标"), "暂无图标"),
            Lang::En => ("System tray", format!("{n} icons"), "No icons yet"),
        };
        self.pop_header(r, rc, title, &sub, family, fscale, crisp, ca);
        let items = self.tray_items.clone();
        for it in &items {
            if let std::collections::hash_map::Entry::Vacant(e) = self.tray_art.entry(it.icon_id) {
                e.insert(it.icon.as_ref().and_then(|b| r.decode_icon(b)));
            }
        }
        let pad = 16.0;
        let top = rc.y + 58.0;
        // What fits once open: by the height of the moment the last row waited for the very end.
        let max_rows = ((self.pop_max_h - 62.0 - 40.0) / TRAY_CELL).floor().max(1.0) as usize;
        let mut tip: Option<String> = None;
        for (i, it) in items.iter().enumerate().take(max_rows * TRAY_COLS) {
            let cx = rc.x + pad + (i % TRAY_COLS) as f32 * TRAY_CELL;
            let cy = top + (i / TRAY_COLS) as f32 * TRAY_CELL;
            if cy >= rc.y + rc.h {
                break; // not uncovered yet
            }
            let cell = RectF {
                x: cx + 2.0,
                y: cy + 2.0,
                w: TRAY_CELL - 4.0,
                h: TRAY_CELL - 4.0,
            };
            if self.hover_at(cell) {
                r.fill_rounded_rect(cell.x, cell.y, cell.w, cell.h, 8.0, Rgba::new(1.0, 1.0, 1.0, 0.13 * ca));
                tip = Some(it.tip.clone());
            }
            let (icx, icy) = (cx + TRAY_CELL * 0.5, cy + TRAY_CELL * 0.5);
            if let Some(Some(art)) = self.tray_art.get(&it.icon_id) {
                // The size Windows' own tray uses (16 DIP); the tray host already resampled the
                // icon to that many screen pixels, so on the pixel grid it is drawn 1:1.
                let k = r.px_scale();
                let d = (TRAY_ICON_DIP * k).ceil() / k;
                let ix = ((icx - d * 0.5) * k).round() / k;
                let iy = ((icy - d * 0.5) * k).round() / k;
                // Faded through the brush: a layer per icon was an offscreen surface each.
                r.draw_art_cover_alpha(art, ix, iy, d, d, 0.0, ca);
            } else {
                let name = it.tip.split_whitespace().next().unwrap_or("?").to_string();
                self.draw_app_avatar(r, &name, icx, icy, ca, family, fscale, crisp);
            }
            if live {
                self.widgets.push(HitItem {
                    rect: cell,
                    action: WidgetAction::TrayIcon(it.key),
                });
            }
        }
        let line = match tip {
            Some(t) => t.lines().next().unwrap_or("").trim().to_string(),
            None if n == 0 => empty.to_string(),
            None => String::new(),
        };
        if !line.is_empty() {
            r.draw_text(
                &line,
                rc.x + pad + 4.0,
                rc.y + rc.h - 34.0,
                rc.w - pad * 2.0 - 8.0,
                22.0,
                family,
                11.5 * fscale,
                500,
                Rgba::new(1.0, 1.0, 1.0, 0.72 * ca),
                TextAlign::Left,
                crisp,
            );
        }
    }

    /// App icon (or a letter avatar tinted from the name) centered at (ax, mid).
    #[allow(clippy::too_many_arguments)]
    fn draw_app_avatar(&self, r: &mut NativeRenderer, name: &str, ax: f32, mid: f32, ca: f32, family: &str, fscale: f32, crisp: bool) {
        if let Some(Some(icon)) = self.app_icons.get(name) {
            r.draw_art_cover_alpha(icon, ax - 11.0, mid - 11.0, 22.0, 22.0, 5.0, ca);
            return;
        }
        let hsh = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        let pal = [
            Rgba::u8(56, 189, 248, 1.0),
            Rgba::u8(167, 139, 250, 1.0),
            Rgba::u8(52, 211, 153, 1.0),
            Rgba::u8(251, 191, 36, 1.0),
            Rgba::u8(244, 114, 182, 1.0),
            Rgba::u8(248, 113, 113, 1.0),
        ];
        let av = pal[(hsh % pal.len() as u32) as usize];
        r.fill_circle(ax, mid, 11.0, av.with_alpha(0.85 * ca));
        let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        r.draw_text(&initial, ax - 11.0, mid - 11.0, 22.0, 22.0, family, 11.0 * fscale, 700, Rgba::new(1.0, 1.0, 1.0, ca), TextAlign::Center, crisp);
    }

    fn render_notif_chip(
        &mut self,
        r: &mut NativeRenderer,
        family: &str,
        fscale: f32,
        base_w: u16,
        crisp: bool,
    ) -> Option<RectF> {
        let t = self.notif_chip_t;
        let geo = match (self.bar_rect, self.notif_chip.clone()) {
            (Some(bar), Some(notif)) if t > 0.001 => Some((bar, notif)),
            _ => None,
        };
        let Some((bar, notif)) = geo else {
            self.notif_chip_rect = None;
            if self.notif_tail > 0 {
                self.notif_tail -= 1;
                return self.notif_last_area;
            }
            return None;
        };
        let lang = Lang::from_code(&self.config.language);
        let brand_col = Rgba::from_hex(notif.accent_hex, 1.0);
        let (line1, line2) = notif_text_lines(&notif, lang);

        // A card just below the bar's right end (outside the bar, so the pills stay visible),
        // larger than the bar's own pills so it reads easily.
        let h = 60.0;
        let badge = 40.0;
        let lead = (h - badge) * 0.5;
        let close_d = 24.0;
        let rad = 22.0;
        let t1_sz = 13.5 * fscale;
        let t2_sz = 12.0 * fscale;
        // Full text, as wide as the bar's right half allows (past the Island in the middle).
        let max_text = (bar.w * 0.5 - 300.0).max(180.0);
        if self.notif_chip_w.0 != notif.id {
            let w1 = r.measure_text_width(&line1, family, t1_sz, 700);
            let w2 = if line2.is_empty() {
                0.0
            } else {
                r.measure_text_width(&line2, family, t2_sz, base_w)
            };
            self.notif_chip_w = (notif.id, (w1.max(w2) + 2.0).ceil().max(80.0));
        }
        let text_w = self.notif_chip_w.1.min(max_text);
        let w = lead + badge + 12.0 + text_w + 14.0 + close_d + 16.0;
        let x = bar.x + bar.w - w;
        // Slides down out of the bar
        let home_y = bar.y + bar.h + 6.0;
        let y = home_y - (1.0 - t) * 12.0;
        self.notif_home = Some(RectF { x, y: home_y, w, h });

        self.sync_panel(2, Some((x, y, w, h, rad)), t);
        let clipped = r.push_frame_clip();
        let fading = t < 0.995;
        if fading {
            r.push_opacity_layer_in(t, (x - 12.0, y - 8.0, w + 24.0, h + 26.0));
        }
        let art_op = if self.config.ambient_glow && self.media.has_session {
            0.58
        } else {
            0.0
        };
        let art = if art_op > 0.0 { self.art.as_ref() } else { None };
        r.draw_liquid_capsule(
            x,
            y,
            w,
            h,
            rad,
            &self.config.glass_preset,
            self.config.glass_opacity,
            self.config.specular_intensity,
            self.config.shadow_intensity,
            false,
            art,
            art_op,
        );

        // App logo (from the toast), else the brand badge squircle
        let ix = x + lead;
        let iy = y + (h - badge) * 0.5;
        let logo = self
            .notif_icon
            .as_ref()
            .filter(|(id, _)| *id == notif.id)
            .and_then(|(_, a)| a.as_ref());
        if let Some(logo) = logo {
            r.draw_art_cover(logo, ix, iy, badge, badge, badge * 0.22);
        } else {
        r.fill_rounded_rect(ix, iy, badge, badge, badge * 0.31, brand_col.with_alpha(0.92));
        r.draw_rounded_rect(
            ix,
            iy,
            badge,
            badge,
            badge * 0.31,
            1.0,
            Rgba::new(1.0, 1.0, 1.0, 0.30),
        );
        let badge_txt_col = if notif.accent_hex == "#E2E8F0" {
            Rgba::u8(15, 23, 42, 0.96)
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.98)
        };
        r.draw_text(
            notif.badge_text,
            ix,
            iy,
            badge,
            badge,
            family,
            if notif.badge_text.len() > 1 {
                12.0 * fscale
            } else {
                16.0 * fscale
            },
            700,
            badge_txt_col,
            TextAlign::Center,
            crisp,
        );
        }

        // Title + body
        let tx = ix + badge + 12.0;
        r.push_rect_clip(tx, y, text_w, h);
        if line2.is_empty() {
            r.draw_text(
                &line1,
                tx,
                y,
                text_w + 40.0,
                h,
                family,
                t1_sz,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98),
                TextAlign::Left,
                crisp,
            );
        } else {
            let l1_h = 19.0;
            let l2_h = 17.0;
            let top = y + (h - l1_h - l2_h) * 0.5;
            r.draw_text(
                &line1,
                tx,
                top,
                text_w + 40.0,
                l1_h,
                family,
                t1_sz,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98),
                TextAlign::Left,
                crisp,
            );
            r.draw_text(
                &line2,
                tx,
                top + l1_h,
                text_w + 40.0,
                l2_h,
                family,
                t2_sz,
                base_w,
                Rgba::new(1.0, 1.0, 1.0, 0.74),
                TextAlign::Left,
                crisp,
            );
        }
        r.pop_rect_clip();

        // Dismiss button (Liquid Glass)
        let close_rect = RectF {
            x: x + w - 16.0 - close_d,
            y: y + (h - close_d) * 0.5,
            w: close_d,
            h: close_d,
        };
        let ccx = close_rect.x + close_d * 0.5;
        let ccy = close_rect.y + close_d * 0.5;
        let hov = close_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(ccx, ccy, close_d * 0.5, hov, false, false, brand_col);
        let arm = 4.2;
        let icon_col = r.ink(Rgba::new(1.0, 1.0, 1.0, 0.90));
        r.draw_line(ccx - arm, ccy - arm, ccx + arm, ccy + arm, 1.5, icon_col);
        r.draw_line(ccx + arm, ccy - arm, ccx - arm, ccy + arm, 1.5, icon_col);
        if fading {
            r.pop_layer();
        }
        if clipped {
            r.pop_rect_clip();
        }

        let rect = RectF { x, y, w, h };
        self.notif_chip_rect = Some(rect);
        if t > 0.5 && self.active_notif.is_some() {
            self.widgets.push(HitItem {
                rect: RectF {
                    x,
                    y,
                    w: (close_rect.x - x - 2.0).max(10.0),
                    h,
                },
                action: WidgetAction::OpenNotif,
            });
            self.widgets.push(HitItem {
                rect: close_rect,
                action: WidgetAction::DismissNotif,
            });
        }
        // Present the card + its shadow (and keep clearing it for a few frames after it moves)
        let area = RectF {
            x: x - 14.0,
            y: y - 10.0,
            w: w + 28.0,
            h: h + 30.0,
        };
        self.notif_last_area = Some(match self.notif_last_area {
            Some(prev) if self.notif_tail > 0 => union_rectf(prev, area),
            _ => area,
        });
        self.notif_tail = 3;
        self.notif_last_area
    }

    /// "Click again to shut down", left of the armed power button (over whatever is there).
    fn render_power_ask(&mut self, r: &mut NativeRenderer, family: &str, fscale: f32) {
        let Some((restart, _)) = self.power_confirm else {
            return;
        };
        let left = self
            .widgets
            .iter()
            .filter(|w| matches!(w.action, WidgetAction::Power(_)))
            .map(|w| w.rect)
            .min_by(|a, b| a.x.total_cmp(&b.x));
        let Some(left) = left else {
            return;
        };
        let tr = i18n::tr(Lang::from_code(&self.config.language));
        let txt = if restart { tr.restart_ask } else { tr.power_off_ask };
        let size = 10.5 * fscale;
        let w = r.measure_text_width(txt, family, size, 600).ceil() + 20.0;
        let rect = RectF { x: left.x - 6.0 - w, y: left.y + 2.0, w, h: 23.0 };
        r.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 11.5, Rgba::u8(200, 48, 48, 1.0));
        let col = Rgba::new(1.0, 1.0, 1.0, 0.98);
        r.draw_text(txt, rect.x, rect.y, rect.w, rect.h, family, size, 600, col, TextAlign::Center, false);
        self.widgets.push(HitItem {
            rect,
            action: WidgetAction::Power(restart),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_now_playing(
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
        let s = self.config.scale.clamp(0.85, 1.25);
        let pad_x = 16.0 * s;
        let pad_r = pad_x + 10.0 * s; // Extra right gutter for the vertical page-indicator dots
        let pad_y = 14.0 * s;
        let art_sz = (60.0 * s).round();
        let art_x = cx + pad_x;
        let art_y = cy + pad_y;
        let art_r = 14.0 * s;
        let tr = i18n::tr(Lang::from_code(&self.config.language));
        let neutral_glass = Rgba::new(0.86, 0.90, 0.96, 1.0);

        // Top-right Liquid Glass utility buttons: Shut Down, Restart, Lock | Audio Output, Settings
        let gear_rect = RectF {
            x: cx + cw - pad_r - 27.0,
            y: art_y - 2.0,
            w: 27.0,
            h: 27.0,
        };
        let out_rect = RectF {
            x: gear_rect.x - 32.0,
            y: art_y - 2.0,
            w: 27.0,
            h: 27.0,
        };
        // The buttons that act on the PC, set apart from the app's own two
        let lock_rect = RectF {
            x: out_rect.x - 47.0,
            y: art_y - 2.0,
            w: 27.0,
            h: 27.0,
        };
        let line_x = out_rect.x - 10.0;
        r.draw_line(line_x, art_y + 3.5, line_x, art_y + 19.5, 1.0, Rgba::new(1.0, 1.0, 1.0, 0.26));
        let mut left_btn = lock_rect;
        for restart in [true, false] {
            let b = RectF { x: left_btn.x - 32.0, ..left_btn };
            left_btn = b;
            let armed = self.power_confirm.is_some_and(|(p, _)| p == restart);
            let hov = b.contains(self.mouse_x, self.mouse_y);
            let (bx, by) = (b.x + 13.5, b.y + 13.5);
            r.draw_glass_circle_btn(bx, by, 13.5, hov, false, false, accent);
            if armed {
                r.fill_circle(bx, by, 13.5, Rgba::u8(239, 68, 68, 0.92));
            }
            let col = Rgba::new(1.0, 1.0, 1.0, 0.94);
            if restart {
                draw_restart_icon(r, bx, by, col);
            } else {
                draw_power_icon(r, bx, by, col);
            }
            self.widgets.push(HitItem {
                rect: b,
                action: WidgetAction::Power(restart),
            });
        }

        let lock_hov = lock_rect.contains(self.mouse_x, self.mouse_y);
        let (lx, ly) = (lock_rect.x + 13.5, lock_rect.y + 13.5);
        r.draw_glass_circle_btn(lx, ly, 13.5, lock_hov, false, false, accent);
        draw_lock_icon(r, lx, ly, Rgba::new(1.0, 1.0, 1.0, 0.94));
        self.widgets.push(HitItem {
            rect: lock_rect,
            action: WidgetAction::LockPc,
        });

        let out_hov = out_rect.contains(self.mouse_x, self.mouse_y);
        let active_is_hp = self
            .audio_devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.is_headphone)
            .unwrap_or(false);
        r.draw_glass_circle_btn(
            out_rect.x + 13.5,
            out_rect.y + 13.5,
            13.5,
            out_hov,
            self.audio_picker_open,
            false,
            accent,
        );
        let out_icon_col = if self.audio_picker_open {
            accent
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.94)
        };
        if active_is_hp {
            draw_headphone_icon(r, out_rect.x + 13.5, out_rect.y + 13.5, out_icon_col);
        } else {
            draw_speaker_output_icon(r, out_rect.x + 13.5, out_rect.y + 13.5, out_icon_col);
        }
        self.widgets.push(HitItem {
            rect: out_rect,
            action: WidgetAction::ToggleAudioPicker,
        });

        let gear_hov = gear_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            gear_rect.x + 13.5,
            gear_rect.y + 13.5,
            13.5,
            gear_hov,
            false,
            false,
            accent,
        );
        draw_gear_icon(
            r,
            gear_rect.x + 13.5,
            gear_rect.y + 13.5,
            Rgba::new(1.0, 1.0, 1.0, 0.94),
        );
        self.widgets.push(HitItem {
            rect: gear_rect,
            action: WidgetAction::OpenStudio,
        });

        // Vertical 4-dot page rail on the right edge (matches vertical scroll wheel direction!)
        let draw_page_dots = |r: &mut NativeRenderer,
                              widgets: &mut Vec<HitItem>,
                              active_panel: ExpandedPanel| {
            let dot_x = cx + cw - 9.5 * s;
            let panels = [
                ExpandedPanel::Media,
                ExpandedPanel::Shelf,
                ExpandedPanel::Focus,
            ];
            let spacing = 12.5;
            let total_h = (panels.len() as f32 - 1.0) * spacing;
            let start_y = cy + (ch - total_h) * 0.5;
            for (i, panel) in panels.iter().enumerate() {
                let dy = start_y + i as f32 * spacing;
                let is_cur = *panel == active_panel;
                if is_cur {
                    r.fill_rounded_rect(dot_x - 1.9, dy - 5.5, 3.8, 11.0, 1.9, accent);
                } else {
                    r.fill_circle(dot_x, dy, 2.2, Rgba::new(1.0, 1.0, 1.0, 0.34));
                }
                widgets.push(HitItem {
                    rect: RectF {
                        x: dot_x - 6.5,
                        y: dy - 6.0,
                        w: 13.0,
                        h: 12.0,
                    },
                    action: WidgetAction::SelectExpandedPanel(*panel),
                });
            }
        };

        // Alternate expanded pages (scrolled vertically via mouse wheel): Focus, Shelf, System Monitor!
        // Drawn cleanly WITHOUT album art underneath and with neutral Liquid Glass surfaces!
        if self.expanded_panel == ExpandedPanel::Focus {
            let hdr_txt = tr.focus_title.to_uppercase();
            let hdr_w = (r.measure_text_width(&hdr_txt, family, 10.0 * fscale, 700).ceil() + 20.0)
                .clamp(68.0, 180.0);
            r.draw_glass_pill_btn(art_x, art_y + 2.0, hdr_w, 20.0, 10.0, false, false, accent);
            r.draw_text(
                &hdr_txt,
                art_x,
                art_y + 2.0,
                hdr_w,
                20.0,
                family,
                10.0 * fscale,
                700,
                accent,
                TextAlign::Center,
                crisp,
            );

            let panel_x = cx + pad_x;
            let panel_y = cy + 48.0 * s;
            let panel_w = (cw - pad_x - pad_r).max(120.0);
            let panel_h = (ch - 62.0 * s).max(96.0);
            r.draw_liquid_glass_panel(
                panel_x,
                panel_y,
                panel_w,
                panel_h,
                16.0 * s,
                neutral_glass,
                self.config.specular_intensity,
            );
            // Preset duration pills: 25m / 5m / 15m
            let presets: [(u32, &str); 3] = [(25, "25m"), (5, "5m"), (15, "15m")];
            let pw = 52.0;
            let ph = 24.0;
            let mut px = panel_x + 14.0;
            let py = panel_y + 12.0;
            for (mins, lbl) in presets {
                let pr = RectF {
                    x: px,
                    y: py,
                    w: pw,
                    h: ph,
                };
                let active = self.focus_total_secs == mins * 60;
                let hov = pr.contains(self.mouse_x, self.mouse_y);
                r.draw_glass_pill_btn(pr.x, pr.y, pr.w, pr.h, 12.0, hov, active, accent);
                r.draw_text(
                    lbl,
                    pr.x,
                    pr.y,
                    pr.w,
                    pr.h,
                    family,
                    11.5 * fscale,
                    700,
                    if active {
                        accent
                    } else {
                        Rgba::new(1.0, 1.0, 1.0, 0.90)
                    },
                    TextAlign::Center,
                    crisp,
                );
                self.widgets.push(HitItem {
                    rect: pr,
                    action: WidgetAction::FocusSetMinutes(mins),
                });
                px += pw + 8.0;
            }

            // Large crisp countdown clock
            let clock_txt = format!(
                "{:02}:{:02}",
                self.focus_rem_secs / 60,
                self.focus_rem_secs % 60
            );
            r.draw_text(
                &clock_txt,
                panel_x + 14.0,
                panel_y + 42.0,
                170.0,
                52.0,
                family,
                34.0 * fscale,
                700,
                if self.focus_running {
                    accent
                } else {
                    Rgba::new(1.0, 1.0, 1.0, 0.98)
                },
                TextAlign::Left,
                crisp,
            );

            // Start/Pause + Reset Liquid Glass action buttons on right
            let btn_w = 88.0;
            let btn_h = 30.0;
            let run_rect = RectF {
                x: panel_x + panel_w - btn_w * 2.0 - 22.0,
                y: panel_y + panel_h - btn_h - 14.0,
                w: btn_w,
                h: btn_h,
            };
            let run_hov = run_rect.contains(self.mouse_x, self.mouse_y);
            r.draw_glass_pill_btn(
                run_rect.x,
                run_rect.y,
                run_rect.w,
                run_rect.h,
                15.0,
                run_hov,
                self.focus_running,
                accent,
            );
            r.draw_text(
                if self.focus_running {
                    tr.focus_pause
                } else {
                    tr.focus_start
                },
                run_rect.x,
                run_rect.y,
                run_rect.w,
                run_rect.h,
                family,
                12.0 * fscale,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98),
                TextAlign::Center,
                crisp,
            );
            self.widgets.push(HitItem {
                rect: run_rect,
                action: WidgetAction::FocusToggleRun,
            });

            let reset_rect = RectF {
                x: panel_x + panel_w - btn_w - 14.0,
                y: panel_y + panel_h - btn_h - 14.0,
                w: btn_w,
                h: btn_h,
            };
            let reset_hov = reset_rect.contains(self.mouse_x, self.mouse_y);
            r.draw_glass_pill_btn(
                reset_rect.x,
                reset_rect.y,
                reset_rect.w,
                reset_rect.h,
                15.0,
                reset_hov,
                false,
                accent,
            );
            r.draw_text(
                tr.focus_reset,
                reset_rect.x,
                reset_rect.y,
                reset_rect.w,
                reset_rect.h,
                family,
                12.0 * fscale,
                600,
                Rgba::new(1.0, 1.0, 1.0, 0.88),
                TextAlign::Center,
                crisp,
            );
            self.widgets.push(HitItem {
                rect: reset_rect,
                action: WidgetAction::FocusReset,
            });
            draw_page_dots(r, &mut self.widgets, ExpandedPanel::Focus);
            return;
        }

        if self.expanded_panel == ExpandedPanel::Shelf {
            let hdr_txt = tr.shelf_title.to_uppercase();
            let hdr_w = (r.measure_text_width(&hdr_txt, family, 10.0 * fscale, 700).ceil() + 20.0)
                .clamp(68.0, 180.0);
            r.draw_glass_pill_btn(art_x, art_y + 2.0, hdr_w, 20.0, 10.0, false, false, accent);
            r.draw_text(
                &hdr_txt,
                art_x,
                art_y + 2.0,
                hdr_w,
                20.0,
                family,
                10.0 * fscale,
                700,
                accent,
                TextAlign::Center,
                crisp,
            );
            if !self.config.pinned_files.is_empty() {
                let clr_rect = RectF {
                    x: art_x + hdr_w + 8.0,
                    y: art_y + 2.0,
                    w: 52.0,
                    h: 20.0,
                };
                let clr_hov = clr_rect.contains(self.mouse_x, self.mouse_y);
                r.draw_glass_pill_btn(
                    clr_rect.x,
                    clr_rect.y,
                    clr_rect.w,
                    clr_rect.h,
                    10.0,
                    clr_hov,
                    false,
                    accent,
                );
                r.draw_text(
                    tr.shelf_clear,
                    clr_rect.x,
                    clr_rect.y,
                    clr_rect.w,
                    clr_rect.h,
                    family,
                    10.0 * fscale,
                    600,
                    Rgba::new(1.0, 1.0, 1.0, 0.88),
                    TextAlign::Center,
                    crisp,
                );
                self.widgets.push(HitItem {
                    rect: clr_rect,
                    action: WidgetAction::ShelfClearAll,
                });
            }

            let panel_x = cx + pad_x;
            let panel_y = cy + 48.0 * s;
            let panel_w = (cw - pad_x - pad_r).max(120.0);
            let panel_h = (ch - 62.0 * s).max(96.0);
            r.draw_liquid_glass_panel(
                panel_x,
                panel_y,
                panel_w,
                panel_h,
                16.0 * s,
                neutral_glass,
                self.config.specular_intensity,
            );

            if self.config.pinned_files.is_empty() {
                r.draw_text(
                    tr.shelf_empty,
                    panel_x + 16.0,
                    panel_y + 8.0,
                    panel_w - 32.0,
                    panel_h - 16.0,
                    family,
                    12.0 * fscale,
                    base_w,
                    Rgba::new(1.0, 1.0, 1.0, 0.66),
                    TextAlign::Center,
                    crisp,
                );
            } else {
                let mut ry = panel_y + 10.0;
                let row_h = 28.0;
                for (idx, path) in self.config.pinned_files.iter().take(5).enumerate() {
                    let row_rect = RectF {
                        x: panel_x + 10.0,
                        y: ry,
                        w: panel_w - 20.0,
                        h: row_h,
                    };
                    let name = std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path.as_str());
                    let open_rect = RectF {
                        x: row_rect.x,
                        y: row_rect.y,
                        w: (row_rect.w - 58.0).max(40.0),
                        h: row_h,
                    };
                    let drag_rect = RectF {
                        x: row_rect.x + row_rect.w - 54.0,
                        y: row_rect.y + 2.0,
                        w: 24.0,
                        h: 24.0,
                    };
                    let rm_rect = RectF {
                        x: row_rect.x + row_rect.w - 26.0,
                        y: row_rect.y + 2.0,
                        w: 24.0,
                        h: 24.0,
                    };
                    let open_hov = open_rect.contains(self.mouse_x, self.mouse_y);
                    r.fill_rounded_rect(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        9.0,
                        Rgba::new(1.0, 1.0, 1.0, if open_hov { 0.14 } else { 0.07 }),
                    );
                    draw_folder_icon(r, row_rect.x + 14.0, row_rect.y + row_h * 0.5, accent);
                    r.draw_text(
                        name,
                        row_rect.x + 28.0,
                        row_rect.y,
                        (open_rect.w - 32.0).max(20.0),
                        row_h,
                        family,
                        11.5 * fscale,
                        600,
                        Rgba::new(1.0, 1.0, 1.0, 0.94),
                        TextAlign::Left,
                        crisp,
                    );
                    self.widgets.push(HitItem {
                        rect: open_rect,
                        action: WidgetAction::ShelfOpenFile(idx),
                    });

                    let drag_hov = drag_rect.contains(self.mouse_x, self.mouse_y);
                    r.draw_glass_circle_btn(
                        drag_rect.x + 12.0,
                        drag_rect.y + 12.0,
                        11.5,
                        drag_hov,
                        false,
                        false,
                        accent,
                    );
                    draw_drag_handle_icon(
                        r,
                        drag_rect.x + 12.0,
                        drag_rect.y + 12.0,
                        Rgba::new(1.0, 1.0, 1.0, 0.85),
                    );
                    self.widgets.push(HitItem {
                        rect: drag_rect,
                        action: WidgetAction::ShelfDragFile(idx),
                    });

                    let rm_hov = rm_rect.contains(self.mouse_x, self.mouse_y);
                    r.draw_glass_circle_btn(
                        rm_rect.x + 12.0,
                        rm_rect.y + 12.0,
                        11.5,
                        rm_hov,
                        false,
                        false,
                        Rgba::u8(248, 113, 113, 1.0),
                    );
                    draw_close_icon(
                        r,
                        rm_rect.x + 12.0,
                        rm_rect.y + 12.0,
                        Rgba::new(1.0, 1.0, 1.0, 0.78),
                    );
                    self.widgets.push(HitItem {
                        rect: rm_rect,
                        action: WidgetAction::ShelfRemoveFile(idx),
                    });
                    ry += row_h + 6.0;
                }
            }
            draw_page_dots(r, &mut self.widgets, ExpandedPanel::Shelf);
            return;
        }

        // Media page: Album artwork + source badge + metadata + controls
        let art_rect = RectF {
            x: art_x,
            y: art_y,
            w: art_sz,
            h: art_sz,
        };
        let art_hov = self.media.has_session && art_rect.contains(self.mouse_x, self.mouse_y);
        if let Some(ref art) = self.art {
            r.draw_art_cover(art, art_x, art_y, art_sz, art_sz, art_r);
            r.draw_rounded_rect(
                art_x,
                art_y,
                art_sz,
                art_sz,
                art_r,
                if art_hov { 1.5 } else { 1.0 },
                if art_hov {
                    accent.with_alpha(0.75)
                } else {
                    Rgba::new(1.0, 1.0, 1.0, 0.28)
                },
            );
        } else {
            r.draw_glass_pill_btn(art_x, art_y, art_sz, art_sz, art_r, art_hov, false, accent);
            draw_music_icon(r, art_x + art_sz * 0.5, art_y + art_sz * 0.5, 13.0 * s, accent);
        }
        if self.media.has_session {
            self.widgets.push(HitItem {
                rect: art_rect,
                action: WidgetAction::ActivateMediaSource,
            });
        }

        // Metadata column
        let meta_x = art_x + art_sz + 13.0;
        let meta_w = (cw - pad_x - pad_r - art_sz - 13.0).max(120.0);

        let mut source_txt = if self.media.has_session {
            if self.media.app_name.is_empty() {
                tr.source_media.to_string()
            } else {
                self.media.app_name.to_uppercase()
            }
        } else {
            tr.source_fallback.to_string()
        };
        let badge_sig = hash_measure_sig(&source_txt, family, 10.0 * fscale, 700);
        let mut badge_txt_w = if self.np_badge_w_sig == badge_sig {
            self.np_badge_w
        } else {
            let w = r
                .measure_text_width(&source_txt, family, 10.0 * fscale, 700)
                .ceil();
            self.np_badge_w_sig = badge_sig;
            self.np_badge_w = w;
            w
        };
        // Hide button: as wide as its longer label,
        // so nothing moves when it arms.
        let can_hide = self.media.has_session && !self.media.raw_app_id.is_empty();
        let hide_w = if can_hide {
            let l = r.measure_text_width(tr.media_hide, family, 10.0 * fscale, 600);
            let a = r.measure_text_width(tr.media_hide_ask, family, 10.0 * fscale, 600);
            (l.max(a) + 16.0).ceil()
        } else {
            0.0
        };
        let switch_w = if self.media.session_count > 1 { 40.0 } else { 0.0 };
        let badge_max = if can_hide {
            (left_btn.x - 8.0 - meta_x - switch_w - hide_w - 6.0).clamp(48.0, 156.0)
        } else {
            156.0
        };
        if let Some(png) = self.media_icon_png.take() {
            self.media_icon = r.decode_art(&png);
        }
        // The app's icon (or a note while there is none), then its name
        let icon_w = if self.media.has_session { MEDIA_ICON + 5.0 } else { 0.0 };
        if badge_txt_w + icon_w + 14.0 > badge_max && !self.media.app_name.is_empty() {
            // Too long in capitals: as the app writes it, which is narrower
            source_txt.clone_from(&self.media.app_name);
            badge_txt_w = r.measure_text_width(&source_txt, family, 10.0 * fscale, 700).ceil();
        }
        let badge_w = (badge_txt_w + icon_w + 18.0).clamp(48.0, badge_max);
        let badge_h = 19.0;
        let badge_rect = RectF {
            x: meta_x,
            y: art_y,
            w: badge_w,
            h: badge_h,
        };
        let badge_hov = self.media.has_session && badge_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_pill_btn(
            meta_x,
            art_y,
            badge_w,
            badge_h,
            badge_h * 0.5,
            badge_hov,
            false,
            accent,
        );
        let white = Rgba::new(1.0, 1.0, 1.0, 0.96);
        let group_x = meta_x + ((badge_w - icon_w - badge_txt_w) * 0.5).max(8.0);
        if self.media.has_session {
            let iy = art_y + (badge_h - MEDIA_ICON) * 0.5;
            if let Some(icon) = &self.media_icon {
                let k = r.px_scale();
                let (ix, iy) = ((group_x * k).round() / k, (iy * k).round() / k);
                r.draw_art_cover(icon, ix, iy, MEDIA_ICON, MEDIA_ICON, 0.0);
            } else {
                draw_music_icon(r, group_x + MEDIA_ICON * 0.4, art_y + badge_h * 0.5, 7.5, white);
            }
        }
        let text_x = group_x + icon_w;
        r.draw_text(
            &source_txt,
            text_x,
            art_y,
            (meta_x + badge_w - 6.0 - text_x).min(badge_txt_w + 2.0),
            badge_h,
            family,
            10.0 * fscale,
            700,
            white,
            TextAlign::Center,
            crisp,
        );
        if self.media.has_session {
            self.widgets.push(HitItem {
                rect: badge_rect,
                action: WidgetAction::ActivateMediaSource,
            });
        }

        if self.media.session_count > 1 {
            let sw_txt = format!("{}/{}", self.media.session_index + 1, self.media.session_count);
            let sw_rect = RectF {
                x: meta_x + badge_w + 6.0,
                y: art_y,
                w: 34.0,
                h: badge_h,
            };
            let hov = sw_rect.contains(self.mouse_x, self.mouse_y);
            r.draw_glass_pill_btn(
                sw_rect.x,
                sw_rect.y,
                sw_rect.w,
                sw_rect.h,
                badge_h * 0.5,
                hov,
                false,
                accent,
            );
            r.draw_text(
                &sw_txt,
                sw_rect.x,
                sw_rect.y,
                sw_rect.w,
                sw_rect.h,
                family,
                10.0 * fscale,
                600,
                Rgba::new(1.0, 1.0, 1.0, 0.94),
                TextAlign::Center,
                crisp,
            );
            self.widgets.push(HitItem {
                rect: sw_rect,
                action: WidgetAction::MediaSwitch,
            });
        }

        if can_hide {
            let hb = RectF {
                x: meta_x + badge_w + switch_w + 6.0,
                y: art_y,
                w: hide_w,
                h: badge_h,
            };
            let armed = self.media_hide_confirm.as_ref().is_some_and(|(id, at)| {
                *id == self.media.raw_app_id && at.elapsed().as_secs_f32() <= 3.0
            });
            let hov = hb.contains(self.mouse_x, self.mouse_y);
            r.draw_glass_pill_btn(hb.x, hb.y, hb.w, hb.h, badge_h * 0.5, hov, false, accent);
            if armed {
                r.fill_rounded_rect(hb.x, hb.y, hb.w, hb.h, badge_h * 0.5, Rgba::u8(239, 68, 68, 0.92));
            }
            r.draw_text(
                if armed { tr.media_hide_ask } else { tr.media_hide },
                hb.x,
                hb.y,
                hb.w,
                hb.h,
                family,
                10.0 * fscale,
                600,
                Rgba::new(1.0, 1.0, 1.0, if armed || hov { 0.96 } else { 0.72 }),
                TextAlign::Center,
                crisp,
            );
            self.widgets.push(HitItem {
                rect: hb,
                action: WidgetAction::HideMedia,
            });
        }

        let title = if self.media.has_session {
            if self.media.title.is_empty() {
                tr.now_playing
            } else {
                &self.media.title
            }
        } else {
            tr.ready_title
        };
        let artist = if self.media.has_session {
            if !self.media.artist.is_empty() {
                self.media.artist.as_str()
            } else if !self.media.album.is_empty() {
                self.media.album.as_str()
            } else {
                tr.playing_windows
            }
        } else {
            tr.ready_sub
        };

        // Ping-pong horizontal marquee for long song titles & artists so NOTHING EVER gets truncated with "..."!
        let title_avail_w = (left_btn.x - 8.0 - meta_x).max(70.0);
        let title_sz = 14.2 * fscale;
        let title_sig = hash_measure_sig(title, family, title_sz, 700);
        let title_w = if self.np_title_w_sig == title_sig {
            self.np_title_w
        } else {
            let w = r.measure_text_width(title, family, title_sz, 700).ceil();
            self.np_title_w_sig = title_sig;
            self.np_title_w = w;
            w
        };
        let title_overflow = (title_w - title_avail_w + 8.0).max(0.0);
        r.push_rect_clip(meta_x, art_y + 21.0, title_avail_w, 23.0);
        if title_overflow > 0.5 {
            let off = ping_pong_offset_now(self.title_marquee_secs, title_overflow, 26.0 * s);
            r.draw_text(
                title,
                meta_x - off,
                art_y + 22.0,
                title_w + 24.0,
                21.0,
                family,
                title_sz,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98),
                TextAlign::Left,
                crisp,
            );
        } else {
            r.draw_text(
                title,
                meta_x,
                art_y + 22.0,
                title_avail_w.max(title_w + 20.0),
                21.0,
                family,
                title_sz,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.98),
                TextAlign::Left,
                crisp,
            );
        }
        r.pop_rect_clip();

        let artist_sz = 11.8 * fscale;
        let artist_sig = hash_measure_sig(artist, family, artist_sz, base_w);
        let artist_w = if self.np_artist_w_sig == artist_sig {
            self.np_artist_w
        } else {
            let w = r.measure_text_width(artist, family, artist_sz, base_w).ceil();
            self.np_artist_w_sig = artist_sig;
            self.np_artist_w = w;
            w
        };
        let artist_overflow = (artist_w - meta_w + 8.0).max(0.0);
        r.push_rect_clip(meta_x, art_y + 42.0, meta_w, 19.0);
        if artist_overflow > 0.5 {
            let off = ping_pong_offset_now(self.title_marquee_secs, artist_overflow, 24.0 * s);
            r.draw_text(
                artist,
                meta_x - off,
                art_y + 43.0,
                artist_w + 24.0,
                17.0,
                family,
                artist_sz,
                base_w,
                Rgba::new(1.0, 1.0, 1.0, 0.74),
                TextAlign::Left,
                crisp,
            );
        } else {
            r.draw_text(
                artist,
                meta_x,
                art_y + 43.0,
                meta_w.max(artist_w + 20.0),
                17.0,
                family,
                artist_sz,
                base_w,
                Rgba::new(1.0, 1.0, 1.0, 0.74),
                TextAlign::Left,
                crisp,
            );
        }
        r.pop_rect_clip();
        self.title_has_overflow = title_overflow > 0.5 || artist_overflow > 0.5;

        // Tight, balanced vertical rhythm + optional centered 3-line Liquid Glass Live Lyrics stage!
        let show_lyr = self.lyric_room;
        let lyrics_extra_h = if show_lyr { 92.0 * s } else { 0.0 };
        if show_lyr {
            let stage_x = cx + pad_x;
            let stage_y = cy + 82.0 * s;
            let stage_w = (cw - pad_x - pad_r).max(80.0);
            let stage_h = 84.0 * s;
            let panel_tint = self.art.as_ref().map(|a| a.tint).unwrap_or(accent);
            r.draw_liquid_glass_panel(
                stage_x,
                stage_y,
                stage_w,
                stage_h,
                15.0 * s,
                panel_tint,
                self.config.specular_intensity,
            );

            let tx = stage_x + 12.0 * s;
            let tw = (stage_w - 24.0 * s).max(40.0);
            let cur_sz = 13.0 * fscale;
            let sub_sz = 11.0 * fscale;
            let lyr_align = self.lyric_text_align();

            let exp_sig = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                self.lyrics.track_key.hash(&mut h);
                self.lyric_line_idx.hash(&mut h);
                self.lyric_is_real.hash(&mut h);
                self.lyric_cur_text.hash(&mut h);
                (tw * 2.0).round().to_bits().hash(&mut h);
                (cur_sz * 10.0).round().to_bits().hash(&mut h);
                family.hash(&mut h);
                lyr_align.hash(&mut h);
                h.finish()
            };
            if self.exp_lyr_sig != exp_sig {
                self.exp_lyr_sig = exp_sig;
                let (prev2_txt, prev_txt, cur_txt, next_txt) = self.resolve_lyric_window();
                let prev2_s = prev2_txt.to_string();
                let prev_s = prev_txt.to_string();
                let cur_s = cur_txt.to_string();
                let next_s = next_txt.to_string();
                if !self.lyric_is_real {
                    let intro_title = if !self.lyric_cur_text.is_empty() {
                        self.lyric_cur_text.clone()
                    } else {
                        self.media.title.trim().to_string()
                    };
                    self.exp_lyr_intro =
                        wrap_lyric_to_block(r, &intro_title, tw, family, cur_sz, 700, lyr_align);
                    self.exp_lyr_prev2 = WrappedBlock::default();
                    self.exp_lyr_prev = WrappedBlock::default();
                    self.exp_lyr_cur = WrappedBlock::default();
                    self.exp_lyr_next = WrappedBlock::default();
                } else {
                    self.exp_lyr_intro = WrappedBlock::default();
                    self.exp_lyr_prev2 =
                        wrap_lyric_to_block(r, &prev2_s, tw, family, sub_sz, 500, lyr_align);
                    self.exp_lyr_prev =
                        wrap_lyric_to_block(r, &prev_s, tw, family, sub_sz, 500, lyr_align);
                    self.exp_lyr_cur =
                        wrap_lyric_to_block(r, &cur_s, tw, family, cur_sz, 700, lyr_align);
                    self.exp_lyr_next =
                        wrap_lyric_to_block(r, &next_s, tw, family, sub_sz, 500, lyr_align);
                }
            }

            let prev_wraps = self.exp_lyr_prev.lines.len() > 1;
            let cur_wraps = self.exp_lyr_cur.lines.len() > 1;
            let next_wraps = self.exp_lyr_next.lines.len() > 1;

            let row_h = 16.5 * s;
            let prev_h = if prev_wraps { 25.5 * s } else { row_h };
            let active_h = if cur_wraps { 29.0 * s } else { 19.0 * s };
            let next_h = if next_wraps { 25.5 * s } else { row_h };
            let exp_gap = if prev_wraps || cur_wraps || next_wraps {
                3.5 * s
            } else {
                5.5 * s
            };
            let total_h = prev_h + active_h + next_h + exp_gap * 2.0;
            let top_y = stage_y + (stage_h - total_h) * 0.5;
            let prev_y = top_y;
            let active_y = prev_y + prev_h + exp_gap;
            let next_y = active_y + active_h + exp_gap;
            let t = self.lyric_anim.clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            let shift = row_h * (1.0 - ease);

            r.push_rect_clip(tx, stage_y + 2.0 * s, tw, (stage_h - 4.0 * s).max(1.0));
            if !self.lyric_is_real {
                draw_wrapped_block(
                    r,
                    &self.exp_lyr_intro,
                    tx,
                    stage_y + 6.0 * s,
                    tw,
                    (stage_h - 12.0 * s).max(20.0),
                    family,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.92),
                    lyr_align,
                    crisp,
                );
            } else {
                if t < 0.999 && !self.exp_lyr_prev2.lines.is_empty() {
                    let a = 0.36 * (1.0 - ease);
                    if a > 0.02 {
                        draw_wrapped_block(
                            r,
                            &self.exp_lyr_prev2,
                            tx,
                            prev_y - row_h + shift,
                            tw,
                            row_h,
                            family,
                            500,
                            Rgba::new(1.0, 1.0, 1.0, a),
                            lyr_align,
                            crisp,
                        );
                    }
                }
                if !self.exp_lyr_prev.lines.is_empty() {
                    let a = 0.38 + (0.96 - 0.38) * (1.0 - ease);
                    draw_wrapped_block(
                        r,
                        &self.exp_lyr_prev,
                        tx,
                        prev_y + shift,
                        tw,
                        prev_h,
                        family,
                        500,
                        Rgba::new(1.0, 1.0, 1.0, a),
                        lyr_align,
                        crisp,
                    );
                }
                if !self.exp_lyr_cur.lines.is_empty() {
                    let a = 0.44 + (0.98 - 0.44) * ease;
                    draw_wrapped_block(
                        r,
                        &self.exp_lyr_cur,
                        tx,
                        active_y + shift,
                        tw,
                        active_h,
                        family,
                        700,
                        Rgba::new(1.0, 1.0, 1.0, a),
                        lyr_align,
                        crisp,
                    );
                }
                if !self.exp_lyr_next.lines.is_empty() {
                    let a = 0.44 * ease;
                    if a > 0.02 {
                        draw_wrapped_block(
                            r,
                            &self.exp_lyr_next,
                            tx,
                            next_y + shift,
                            tw,
                            next_h,
                            family,
                            500,
                            Rgba::new(1.0, 1.0, 1.0, a),
                            lyr_align,
                            crisp,
                        );
                    }
                }
            }
            r.pop_rect_clip();

            // Per-song quick lyric sync nudge pill: invisible unless hovering the lyrics box
            // (or showing a tiny saved offset readout when non-zero for an MV!)
            let stage_rect = RectF {
                x: stage_x,
                y: stage_y,
                w: stage_w,
                h: stage_h,
            };
            self.lyrics_stage_rect = Some(stage_rect);
            let song_off = self.current_song_offset();
            let stage_hov = stage_rect.contains(self.mouse_x, self.mouse_y);
            if stage_hov {
                let bh = 18.0;
                let by = stage_y + 5.0;
                let minus_rect = RectF {
                    x: stage_x + stage_w - 86.0,
                    y: by,
                    w: 22.0,
                    h: bh,
                };
                let val_rect = RectF {
                    x: stage_x + stage_w - 62.0,
                    y: by,
                    w: 36.0,
                    h: bh,
                };
                let plus_rect = RectF {
                    x: stage_x + stage_w - 24.0,
                    y: by,
                    w: 20.0,
                    h: bh,
                };
                let m_hov = minus_rect.contains(self.mouse_x, self.mouse_y);
                let v_hov = val_rect.contains(self.mouse_x, self.mouse_y);
                let p_hov = plus_rect.contains(self.mouse_x, self.mouse_y);
                r.draw_glass_pill_btn(
                    minus_rect.x,
                    minus_rect.y,
                    minus_rect.w,
                    minus_rect.h,
                    9.0,
                    m_hov,
                    false,
                    accent,
                );
                r.draw_text(
                    "-",
                    minus_rect.x,
                    minus_rect.y,
                    minus_rect.w,
                    minus_rect.h,
                    family,
                    11.0 * fscale,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.95),
                    TextAlign::Center,
                    crisp,
                );
                self.widgets.push(HitItem {
                    rect: minus_rect,
                    action: WidgetAction::NudgeSongLyricOffset(-0.5),
                });

                r.draw_glass_pill_btn(
                    val_rect.x,
                    val_rect.y,
                    val_rect.w,
                    val_rect.h,
                    9.0,
                    v_hov,
                    song_off.abs() >= 0.05,
                    accent,
                );
                let off_lbl = if song_off.abs() < 0.05 {
                    "0s".to_string()
                } else {
                    format!("{song_off:+.1}s")
                };
                r.draw_text(
                    &off_lbl,
                    val_rect.x,
                    val_rect.y,
                    val_rect.w,
                    val_rect.h,
                    family,
                    9.5 * fscale,
                    700,
                    if song_off.abs() >= 0.05 {
                        accent
                    } else {
                        Rgba::new(1.0, 1.0, 1.0, 0.82)
                    },
                    TextAlign::Center,
                    crisp,
                );
                self.widgets.push(HitItem {
                    rect: val_rect,
                    action: WidgetAction::ResetSongLyricOffset,
                });

                r.draw_glass_pill_btn(
                    plus_rect.x,
                    plus_rect.y,
                    plus_rect.w,
                    plus_rect.h,
                    9.0,
                    p_hov,
                    false,
                    accent,
                );
                r.draw_text(
                    "+",
                    plus_rect.x,
                    plus_rect.y,
                    plus_rect.w,
                    plus_rect.h,
                    family,
                    11.0 * fscale,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.95),
                    TextAlign::Center,
                    crisp,
                );
                self.widgets.push(HitItem {
                    rect: plus_rect,
                    action: WidgetAction::NudgeSongLyricOffset(0.5),
                });
            } else if song_off.abs() >= 0.05 {
                let tag_rect = RectF {
                    x: stage_x + stage_w - 44.0,
                    y: stage_y + 5.0,
                    w: 38.0,
                    h: 16.0,
                };
                r.fill_rounded_rect(
                    tag_rect.x,
                    tag_rect.y,
                    tag_rect.w,
                    tag_rect.h,
                    8.0,
                    Rgba::new(1.0, 1.0, 1.0, 0.12),
                );
                r.draw_text(
                    &format!("{song_off:+.1}s"),
                    tag_rect.x,
                    tag_rect.y,
                    tag_rect.w,
                    tag_rect.h,
                    family,
                    9.0 * fscale,
                    700,
                    accent.with_alpha(0.90),
                    TextAlign::Center,
                    crisp,
                );
            }
        }

        let media_base_h = ((164.0 + if show_lyr { 92.0 } else { 0.0 })
            * self.config.scale.clamp(0.85, 1.25)
            + self.mic_row_h(self.config.scale.clamp(0.85, 1.25)))
        .min(ch);
        let seek_y = cy + 86.0 * s + lyrics_extra_h;
        let eff_dur = if self.media.duration_secs > 0.0 {
            self.media.duration_secs
        } else if self.has_expanded_lyrics() {
            self.lyrics.duration_secs.unwrap_or(0.0)
        } else {
            0.0
        };
        let mut pos_buf = [0u8; 16];
        let mut dur_buf = [0u8; 16];
        let pos_txt = format_duration_buf(self.display_pos_secs, &mut pos_buf);
        let dur_txt = format_duration_buf(eff_dur, &mut dur_buf);
        r.draw_text(
            pos_txt,
            cx + pad_x,
            seek_y,
            36.0,
            20.0,
            family,
            11.0 * fscale,
            600,
            Rgba::new(1.0, 1.0, 1.0, 0.76),
            TextAlign::Left,
            crisp,
        );
        let track_rect = RectF {
            x: cx + pad_x + 42.0,
            y: seek_y,
            w: (cw - pad_x - pad_r - 84.0).max(40.0),
            h: 20.0,
        };
        let pct = if eff_dur > 0.0 {
            (self.display_pos_secs / eff_dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if self.config.progress_style == "wavy" {
            draw_wavy_progress(
                r,
                track_rect,
                pct,
                self.media.is_playing && !self.config.reduce_motion,
                self.wavy_phase,
                accent,
            );
        } else {
            draw_slider(r, track_rect, pct, accent);
        }
        if self.media.has_session && eff_dur > 0.0 {
            self.widgets.push(HitItem {
                rect: track_rect,
                action: WidgetAction::DragSlider {
                    id: SliderId::Seek,
                    min: 0.0,
                    max: self.media.duration_secs as f32,
                },
            });
        }
        r.draw_text(
            dur_txt,
            cx + cw - pad_r - 36.0,
            seek_y,
            36.0,
            20.0,
            family,
            11.0 * fscale,
            600,
            Rgba::new(1.0, 1.0, 1.0, 0.76),
            TextAlign::Right,
            crisp,
        );

        // Bottom controls row: Prev, Play/Pause, Next, EQ, and inline volume (all Liquid Glass!)
        let ctrl_y = cy + 131.0 * s + lyrics_extra_h;
        let prev_rect = RectF {
            x: cx + pad_x,
            y: ctrl_y - 16.0,
            w: 32.0,
            h: 32.0,
        };
        let play_rect = RectF {
            x: cx + pad_x + 40.0,
            y: ctrl_y - 18.0,
            w: 36.0,
            h: 36.0,
        };
        let next_rect = RectF {
            x: cx + pad_x + 84.0,
            y: ctrl_y - 16.0,
            w: 32.0,
            h: 32.0,
        };

        let prev_hov = prev_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            prev_rect.x + 16.0,
            ctrl_y,
            16.0,
            prev_hov,
            false,
            false,
            accent,
        );
        draw_skip_icon(r, prev_rect.x + 16.0, ctrl_y, false, Rgba::new(1.0, 1.0, 1.0, 0.96));
        self.widgets.push(HitItem {
            rect: prev_rect,
            action: WidgetAction::MediaPrev,
        });

        let play_hov = play_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            play_rect.x + 18.0,
            ctrl_y,
            if play_hov { 19.0 } else { 18.0 },
            play_hov,
            false,
            true,
            accent,
        );
        draw_play_pause_icon(
            r,
            play_rect.x + 18.0,
            ctrl_y,
            self.media.is_playing,
            Rgba::new(1.0, 1.0, 1.0, 0.98),
        );
        self.widgets.push(HitItem {
            rect: play_rect,
            action: WidgetAction::MediaToggle,
        });

        let next_hov = next_rect.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            next_rect.x + 16.0,
            ctrl_y,
            16.0,
            next_hov,
            false,
            false,
            accent,
        );
        draw_skip_icon(r, next_rect.x + 16.0, ctrl_y, true, Rgba::new(1.0, 1.0, 1.0, 0.96));
        self.widgets.push(HitItem {
            rect: next_rect,
            action: WidgetAction::MediaNext,
        });

        draw_visualizer_scaled(
            r,
            cx + pad_x + 128.0,
            ctrl_y,
            1.0,
            self.media.is_playing,
            self.eq_phase,
            &self.config.visualizer_style,
            &self.viz_smooth,
            self.spectrum_beat,
            accent,
        );

        // Inline Volume (Liquid Glass mute button)
        let vol_btn = RectF {
            x: cx + cw - pad_r - 134.0,
            y: ctrl_y - 13.5,
            w: 27.0,
            h: 27.0,
        };
        let vol_hov = vol_btn.contains(self.mouse_x, self.mouse_y);
        r.draw_glass_circle_btn(
            vol_btn.x + 13.5,
            ctrl_y,
            13.5,
            vol_hov,
            self.volume.muted,
            false,
            Rgba::u8(248, 113, 113, 1.0),
        );
        draw_volume_icon(
            r,
            vol_btn.x + 13.5,
            ctrl_y,
            self.volume.muted || self.volume.level == 0,
            Rgba::new(1.0, 1.0, 1.0, 0.96),
        );
        self.widgets.push(HitItem {
            rect: vol_btn,
            action: WidgetAction::ToggleMute,
        });

        let vol_track = RectF {
            x: vol_btn.x + 34.0,
            y: ctrl_y - 10.0,
            w: 100.0,
            h: 20.0,
        };
        let vol_pct = if self.volume.muted {
            0.0
        } else {
            self.volume.level as f32 / 100.0
        };
        draw_slider(r, vol_track, vol_pct, accent);
        self.widgets.push(HitItem {
            rect: vol_track,
            action: WidgetAction::DragSlider {
                id: SliderId::Volume,
                min: 0.0,
                max: 100.0,
            },
        });

        // Microphone row right under the volume row (same column): mute button + level slider
        if let Some(mic) = self.mic {
            let mic_y = ctrl_y + MIC_ROW_DIP * s;
            let mic_btn = RectF {
                x: vol_btn.x,
                y: mic_y - 13.5,
                w: 27.0,
                h: 27.0,
            };
            let mic_hov = mic_btn.contains(self.mouse_x, self.mouse_y);
            r.draw_glass_circle_btn(
                mic_btn.x + 13.5,
                mic_y,
                13.5,
                mic_hov,
                mic.muted,
                false,
                Rgba::u8(248, 113, 113, 1.0),
            );
            draw_mic_icon(
                r,
                mic_btn.x + 13.5,
                mic_y,
                mic.muted || mic.level == 0,
                Rgba::new(1.0, 1.0, 1.0, 0.96),
            );
            self.widgets.push(HitItem {
                rect: mic_btn,
                action: WidgetAction::ToggleMicMute,
            });
            let mic_track = RectF {
                x: mic_btn.x + 34.0,
                y: mic_y - 10.0,
                w: 100.0,
                h: 20.0,
            };
            let mic_pct = if mic.muted {
                0.0
            } else {
                mic.level as f32 / 100.0
            };
            draw_slider(r, mic_track, mic_pct, accent);
            self.widgets.push(HitItem {
                rect: mic_track,
                action: WidgetAction::DragSlider {
                    id: SliderId::MicVolume,
                    min: 0.0,
                    max: 100.0,
                },
            });
        }

        // Inline expandable Audio Output Device Switcher (Speakers / Headphones / Bluetooth)
        let picker_top = cy + media_base_h + 2.0 - PICKER_PULL_UP;
        let picker_avail = (cy + ch - 10.0) - picker_top;
        if self.audio_picker_open && picker_avail > 28.0 {
            let picker_w = (cw - pad_x - pad_r).max(80.0);
            r.fill_rounded_rect(
                cx + pad_x,
                picker_top,
                picker_w,
                1.0,
                0.5,
                Rgba::new(1.0, 1.0, 1.0, 0.16),
            );
            r.draw_text(
                &tr.audio_output_title.to_uppercase(),
                cx + pad_x,
                picker_top + 6.0,
                picker_w,
                16.0,
                family,
                10.0 * fscale,
                700,
                Rgba::new(1.0, 1.0, 1.0, 0.56),
                TextAlign::Left,
                crisp,
            );

            let list_y = picker_top + 26.0;
            let list_h = (cy + ch - 10.0 - list_y).max(1.0);
            let row_w = picker_w;
            let row_h = 30.0;
            let row_gap = 4.0;

            let out_h = (self.audio_devices.len().max(1) as f32) * (row_h + row_gap) - row_gap;
            let in_head_h = 30.0;
            let in_h = if self.audio_inputs.is_empty() {
                0.0
            } else {
                in_head_h + self.audio_inputs.len() as f32 * (row_h + row_gap) - row_gap
            };
            let total_h = out_h + in_h;
            self.picker_list_rect = Some(RectF {
                x: cx + pad_x - 2.0,
                y: list_y,
                w: row_w + 4.0,
                h: list_h,
            });
            self.picker_max_scroll = (total_h - list_h).max(0.0);
            self.picker_scroll_y = self.picker_scroll_y.clamp(0.0, self.picker_max_scroll);

            r.push_rect_clip(cx + pad_x - 2.0, list_y, row_w + 4.0, list_h);
            if self.audio_devices.is_empty() {
                r.draw_text(
                    tr.audio_no_devices,
                    cx + pad_x,
                    list_y,
                    row_w,
                    row_h,
                    family,
                    11.5 * fscale,
                    base_w,
                    Rgba::new(1.0, 1.0, 1.0, 0.62),
                    TextAlign::Center,
                    crisp,
                );
            } else {
                let mut ry = list_y - self.picker_scroll_y;
                for i in 0..self.audio_devices.len() {
                    let row_rect = RectF {
                        x: cx + pad_x,
                        y: ry,
                        w: row_w,
                        h: row_h,
                    };
                    if row_rect.y + row_rect.h > list_y && row_rect.y < list_y + list_h {
                        let hov = row_rect.contains(self.mouse_x, self.mouse_y);
                        let is_def = self.audio_devices[i].is_default;
                        let is_hp = self.audio_devices[i].is_headphone;
                        r.draw_glass_pill_btn(
                            row_rect.x,
                            row_rect.y,
                            row_rect.w,
                            row_rect.h,
                            10.0,
                            hov,
                            is_def,
                            accent,
                        );
                        let icon_col = if is_def {
                            accent
                        } else {
                            Rgba::new(1.0, 1.0, 1.0, 0.80)
                        };
                        if is_hp {
                            draw_headphone_icon(
                                r,
                                row_rect.x + 15.0,
                                row_rect.y + row_rect.h * 0.5,
                                icon_col,
                            );
                        } else {
                            draw_speaker_output_icon(
                                r,
                                row_rect.x + 15.0,
                                row_rect.y + row_rect.h * 0.5,
                                icon_col,
                            );
                        }
                        r.draw_text(
                            &self.audio_devices[i].name,
                            row_rect.x + 30.0,
                            row_rect.y,
                            (row_rect.w - 56.0).max(40.0),
                            row_rect.h,
                            family,
                            11.5 * fscale,
                            if is_def { 600 } else { base_w },
                            Rgba::new(1.0, 1.0, 1.0, if is_def { 0.98 } else { 0.86 }),
                            TextAlign::Left,
                            crisp,
                        );
                        if is_def {
                            draw_check_icon(
                                r,
                                row_rect.x + row_rect.w - 15.0,
                                row_rect.y + row_rect.h * 0.5,
                                accent,
                            );
                        }
                        self.widgets.push(HitItem {
                            rect: row_rect,
                            action: WidgetAction::SelectAudioDevice(
                                self.audio_devices[i].id.clone(),
                            ),
                        });
                    }
                    ry += row_h + row_gap;
                }
            }

            // Audio Input: microphones, same row style (click = make it the default mic)
            if !self.audio_inputs.is_empty() {
                let head_y = list_y - self.picker_scroll_y + out_h + 4.0;
                r.fill_rounded_rect(
                    cx + pad_x,
                    head_y + 2.0,
                    picker_w,
                    1.0,
                    0.5,
                    Rgba::new(1.0, 1.0, 1.0, 0.12),
                );
                r.draw_text(
                    &tr.audio_input_title.to_uppercase(),
                    cx + pad_x,
                    head_y + 6.0,
                    picker_w,
                    16.0,
                    family,
                    10.0 * fscale,
                    700,
                    Rgba::new(1.0, 1.0, 1.0, 0.56),
                    TextAlign::Left,
                    crisp,
                );
                let mut ry = list_y - self.picker_scroll_y + out_h + in_head_h - 4.0 + row_gap;
                for i in 0..self.audio_inputs.len() {
                    let row_rect = RectF {
                        x: cx + pad_x,
                        y: ry,
                        w: row_w,
                        h: row_h,
                    };
                    if row_rect.y + row_rect.h > list_y && row_rect.y < list_y + list_h {
                        let hov = row_rect.contains(self.mouse_x, self.mouse_y);
                        let is_def = self.audio_inputs[i].is_default;
                        r.draw_glass_pill_btn(
                            row_rect.x,
                            row_rect.y,
                            row_rect.w,
                            row_rect.h,
                            10.0,
                            hov,
                            is_def,
                            accent,
                        );
                        let icon_col = if is_def {
                            accent
                        } else {
                            Rgba::new(1.0, 1.0, 1.0, 0.80)
                        };
                        draw_mic_icon(
                            r,
                            row_rect.x + 15.0,
                            row_rect.y + row_rect.h * 0.5 + 1.0,
                            false,
                            icon_col,
                        );
                        r.draw_text(
                            &self.audio_inputs[i].name,
                            row_rect.x + 30.0,
                            row_rect.y,
                            (row_rect.w - 56.0).max(40.0),
                            row_rect.h,
                            family,
                            11.5 * fscale,
                            if is_def { 600 } else { base_w },
                            Rgba::new(1.0, 1.0, 1.0, if is_def { 0.98 } else { 0.86 }),
                            TextAlign::Left,
                            crisp,
                        );
                        if is_def {
                            draw_check_icon(
                                r,
                                row_rect.x + row_rect.w - 15.0,
                                row_rect.y + row_rect.h * 0.5,
                                accent,
                            );
                        }
                        self.widgets.push(HitItem {
                            rect: row_rect,
                            action: WidgetAction::SelectAudioInput(self.audio_inputs[i].id.clone()),
                        });
                    }
                    ry += row_h + row_gap;
                }
            }
            r.pop_rect_clip();
        } else {
            self.picker_list_rect = None;
        }
        draw_page_dots(r, &mut self.widgets, ExpandedPanel::Media);
    }
}

fn draw_slider(r: &NativeRenderer, rect: RectF, ratio: f32, accent: Rgba) {
    let mid_y = rect.y + rect.h * 0.5;
    let rail_h = 5.0;
    r.fill_rounded_rect(
        rect.x,
        mid_y - rail_h * 0.5,
        rect.w,
        rail_h,
        2.5,
        Rgba::new(1.0, 1.0, 1.0, 0.22),
    );
    let fill_w = (rect.w * ratio.clamp(0.0, 1.0)).max(0.0);
    if fill_w > 1.0 {
        r.fill_rounded_rect(rect.x, mid_y - rail_h * 0.5, fill_w, rail_h, 2.5, accent);
    }
    let thumb_x = rect.x + fill_w;
    r.fill_circle(thumb_x, mid_y, 6.2, Rgba::new(1.0, 1.0, 1.0, 0.98));
}

fn draw_wavy_progress(
    r: &NativeRenderer,
    rect: RectF,
    ratio: f32,
    playing: bool,
    phase: f32,
    accent: Rgba,
) {
    let mid_y = rect.y + rect.h * 0.5;
    let rail_h = 4.4;
    let fill_w = (rect.w * ratio.clamp(0.0, 1.0)).max(0.0);
    // Unplayed flat rail on right
    let rem_x = rect.x + fill_w;
    let rem_w = (rect.w - fill_w).max(0.0);
    if rem_w > 1.0 {
        r.fill_rounded_rect(
            rem_x,
            mid_y - rail_h * 0.5,
            rem_w,
            rail_h,
            2.2,
            Rgba::new(1.0, 1.0, 1.0, 0.22),
        );
    }
    // Animated smooth sinusoidal squiggle along the played portion while playing; flattens when paused!
    if fill_w > 2.0 {
        if playing {
            let amp = 2.6f32;
            let freq = 0.28f32;
            let step = 3.0f32;
            let mut pts = [(0.0f32, 0.0f32); 180];
            let mut n = 0usize;
            let end_x = rect.x + fill_w;
            let mut x = rect.x;
            loop {
                let env = ((x - rect.x) / 8.0)
                    .min((end_x - x) / 8.0)
                    .clamp(0.0, 1.0);
                let py = mid_y + (x * freq - phase).sin() * amp * env;
                pts[n] = (x, py);
                n += 1;
                if x >= end_x || n >= pts.len() {
                    break;
                }
                x = (x + step).min(end_x);
            }
            r.draw_polyline(&pts[..n], 2.8, accent);
        } else {
            r.fill_rounded_rect(rect.x, mid_y - rail_h * 0.5, fill_w, rail_h, 2.2, accent);
        }
    }
    let thumb_x = rect.x + fill_w;
    r.fill_circle(thumb_x, mid_y, 5.8, Rgba::new(1.0, 1.0, 1.0, 0.98));
}

#[allow(clippy::too_many_arguments)]
fn draw_visualizer_scaled(
    r: &NativeRenderer,
    x: f32,
    mid_y: f32,
    scale: f32,
    playing: bool,
    phase: f32,
    style: &str,
    bars: &[f32; 4],
    beat: f32,
    accent: Rgba,
) {
    if style == "pulse" {
        let cx = x + 8.5 * scale;
        let energy = if playing {
            if beat > 0.015 {
                beat.clamp(0.0, 1.0)
            } else {
                (phase * 1.1).sin() * 0.35 + 0.5
            }
        } else {
            0.12
        };
        let outer = (5.0 + energy * 4.5) * scale;
        let core = (3.0 + energy * 2.2) * scale;
        r.fill_circle(cx, mid_y, outer, accent.with_alpha(0.24 + energy * 0.25));
        r.fill_circle(cx, mid_y, core, accent.with_alpha(if playing { 0.98 } else { 0.60 }));
        return;
    }
    // Centered Apple-style 4-bar waveform (tall, symmetric, zero 4<->5 bar jitter!)
    let max_h = 15.5 * scale;
    let bar_w = 2.4 * scale;
    let step = 4.5 * scale;
    for (i, &lvl) in bars.iter().enumerate() {
        let level = if playing {
            lvl.clamp(0.28, 1.0)
        } else {
            0.30
        };
        let bh = max_h * level;
        r.fill_rounded_rect(
            x + i as f32 * step,
            mid_y - bh * 0.5,
            bar_w,
            bh,
            bar_w * 0.5,
            accent.with_alpha(if playing { 0.96 } else { 0.65 }),
        );
    }
}

fn draw_lock_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    // Crisp padlock body
    r.fill_rounded_rect(cx - 4.6, cy - 0.6, 9.2, 6.6, 1.8, color);
    // Shackle arch
    r.draw_line(cx - 2.6, cy - 0.6, cx - 2.6, cy - 3.6, 1.45, color);
    r.draw_line(cx - 2.6, cy - 3.6, cx - 1.2, cy - 5.2, 1.45, color);
    r.draw_line(cx - 1.2, cy - 5.2, cx + 1.2, cy - 5.2, 1.45, color);
    r.draw_line(cx + 1.2, cy - 5.2, cx + 2.6, cy - 3.6, 1.45, color);
    r.draw_line(cx + 2.6, cy - 3.6, cx + 2.6, cy - 0.6, 1.45, color);
}

/// Points of an arc around (cx, cy), from angle `a0` to `a1` (radians, clockwise from the right).
fn arc_points(cx: f32, cy: f32, rad: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
    (0..=24)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / 24.0;
            (cx + rad * a.cos(), cy + rad * a.sin())
        })
        .collect()
}

fn draw_power_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    let top = -std::f32::consts::FRAC_PI_2;
    r.draw_polyline(&arc_points(cx, cy + 0.6, 5.2, top + 0.72, top + std::f32::consts::TAU - 0.72), 1.6, color);
    r.draw_line(cx, cy - 6.2, cx, cy - 0.2, 1.6, color);
}

fn draw_restart_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    let pts = arc_points(cx, cy + 0.4, 5.2, -0.45, -0.45 - std::f32::consts::TAU + 1.15);
    r.draw_polyline(&pts, 1.6, color);
    // Arrow head at the arc's right end, pointing down along it
    let (x, y) = pts[0];
    r.fill_triangle((x - 3.4, y + 0.6), (x + 2.2, y + 1.2), (x + 1.2, y - 4.4), color);
}

fn draw_folder_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    r.draw_rounded_rect(cx - 5.5, cy - 3.2, 11.0, 7.6, 1.8, 1.35, color);
    r.draw_line(cx - 5.0, cy - 4.4, cx - 1.2, cy - 4.4, 1.4, color);
    r.draw_line(cx - 1.2, cy - 4.4, cx + 0.2, cy - 3.2, 1.4, color);
}

fn draw_drag_handle_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    for dy in [-3.2f32, 0.0, 3.2] {
        r.fill_circle(cx - 1.8, cy + dy, 1.0, color);
        r.fill_circle(cx + 1.8, cy + dy, 1.0, color);
    }
}

fn draw_music_icon(r: &NativeRenderer, cx: f32, cy: f32, s: f32, color: Rgba) {
    let color = r.ink(color);
    r.fill_circle(cx - s * 0.35, cy + s * 0.45, s * 0.28, color);
    r.fill_circle(cx + s * 0.45, cy + s * 0.30, s * 0.28, color);
    r.draw_line(
        cx - s * 0.12,
        cy + s * 0.4,
        cx - s * 0.12,
        cy - s * 0.55,
        1.6,
        color,
    );
    r.draw_line(
        cx + s * 0.68,
        cy + s * 0.25,
        cx + s * 0.68,
        cy - s * 0.70,
        1.6,
        color,
    );
    r.draw_line(
        cx - s * 0.12,
        cy - s * 0.55,
        cx + s * 0.68,
        cy - s * 0.70,
        2.0,
        color,
    );
}

fn draw_play_pause_icon(r: &NativeRenderer, cx: f32, cy: f32, playing: bool, color: Rgba) {
    let color = r.ink(color);
    if playing {
        r.fill_rounded_rect(cx - 5.0, cy - 6.0, 3.4, 12.0, 1.2, color);
        r.fill_rounded_rect(cx + 1.6, cy - 6.0, 3.4, 12.0, 1.2, color);
    } else {
        r.fill_triangle((cx - 4.0, cy - 6.5), (cx - 4.0, cy + 6.5), (cx + 6.5, cy), color);
    }
}

fn draw_skip_icon(r: &NativeRenderer, cx: f32, cy: f32, forward: bool, color: Rgba) {
    let color = r.ink(color);
    if forward {
        r.fill_triangle((cx - 5.5, cy - 5.0), (cx - 5.5, cy + 5.0), (cx + 2.5, cy), color);
        r.fill_rounded_rect(cx + 3.2, cy - 5.0, 2.2, 10.0, 1.0, color);
    } else {
        r.fill_rounded_rect(cx - 5.4, cy - 5.0, 2.2, 10.0, 1.0, color);
        r.fill_triangle((cx + 5.5, cy - 5.0), (cx + 5.5, cy + 5.0), (cx - 2.5, cy), color);
    }
}

fn draw_camera_icon(r: &NativeRenderer, cx: f32, cy: f32, ink: Rgba, lens: Rgba) {
    r.fill_rounded_rect(cx - 3.0, cy - 6.5, 6.0, 3.0, 1.0, ink);
    r.fill_rounded_rect(cx - 7.0, cy - 4.5, 14.0, 10.0, 2.5, ink);
    r.fill_circle(cx, cy + 0.5, 3.0, lens);
}

fn draw_mic_icon(r: &NativeRenderer, cx: f32, cy: f32, muted: bool, color: Rgba) {
    let color = r.ink(color);
    r.fill_rounded_rect(cx - 2.6, cy - 7.0, 5.2, 9.0, 2.6, color);
    r.draw_line(cx - 5.0, cy - 2.0, cx - 5.0, cy, 1.3, color);
    r.draw_line(cx + 5.0, cy - 2.0, cx + 5.0, cy, 1.3, color);
    r.draw_line(cx - 5.0, cy, cx - 2.6, cy + 3.6, 1.3, color);
    r.draw_line(cx + 5.0, cy, cx + 2.6, cy + 3.6, 1.3, color);
    r.draw_line(cx - 2.6, cy + 3.6, cx + 2.6, cy + 3.6, 1.3, color);
    r.draw_line(cx, cy + 3.6, cx, cy + 6.5, 1.3, color);
    r.draw_line(cx - 3.0, cy + 6.5, cx + 3.0, cy + 6.5, 1.3, color);
    if muted {
        r.draw_line(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5, 1.5, Rgba::u8(248, 113, 113, 1.0));
    }
}

fn draw_volume_icon(r: &NativeRenderer, cx: f32, cy: f32, muted: bool, color: Rgba) {
    let color = r.ink(color);
    r.fill_rounded_rect(cx - 6.0, cy - 2.5, 3.5, 5.0, 1.0, color);
    r.fill_triangle((cx - 3.0, cy - 2.5), (cx - 3.0, cy + 2.5), (cx + 1.5, cy - 5.5), color);
    r.fill_triangle((cx - 3.0, cy + 2.5), (cx + 1.5, cy - 5.5), (cx + 1.5, cy + 5.5), color);
    if muted {
        r.draw_line(cx + 3.5, cy - 3.0, cx + 7.5, cy + 3.0, 1.4, Rgba::u8(248, 113, 113, 1.0));
        r.draw_line(cx + 7.5, cy - 3.0, cx + 3.5, cy + 3.0, 1.4, Rgba::u8(248, 113, 113, 1.0));
    } else {
        r.draw_line(cx + 4.0, cy - 2.5, cx + 4.0, cy + 2.5, 1.4, color);
        r.draw_line(cx + 6.5, cy - 4.2, cx + 6.5, cy + 4.2, 1.4, color.with_alpha(0.75));
    }
}

fn draw_gear_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    r.draw_circle(cx, cy, 4.2, 1.6, color);
    for i in 0..6 {
        let ang = i as f32 * std::f32::consts::PI / 3.0;
        let x1 = cx + ang.cos() * 4.8;
        let y1 = cy + ang.sin() * 4.8;
        let x2 = cx + ang.cos() * 6.5;
        let y2 = cy + ang.sin() * 6.5;
        r.draw_line(x1, y1, x2, y2, 1.5, color);
    }
}

fn draw_back_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    r.draw_line(cx + 4.0, cy, cx - 4.0, cy, 1.7, color);
    r.draw_line(cx - 4.0, cy, cx - 0.5, cy - 3.8, 1.7, color);
    r.draw_line(cx - 4.0, cy, cx - 0.5, cy + 3.8, 1.7, color);
}

fn draw_close_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    r.draw_line(cx - 4.2, cy - 4.2, cx + 4.2, cy + 4.2, 1.7, color);
    r.draw_line(cx + 4.2, cy - 4.2, cx - 4.2, cy + 4.2, 1.7, color);
}

fn draw_headphone_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    // Crisp headband arch + left/right ear cups
    r.draw_line(cx - 5.2, cy + 0.5, cx - 4.4, cy - 3.2, 1.5, color);
    r.draw_line(cx - 4.4, cy - 3.2, cx - 1.8, cy - 5.2, 1.5, color);
    r.draw_line(cx - 1.8, cy - 5.2, cx + 1.8, cy - 5.2, 1.5, color);
    r.draw_line(cx + 1.8, cy - 5.2, cx + 4.4, cy - 3.2, 1.5, color);
    r.draw_line(cx + 4.4, cy - 3.2, cx + 5.2, cy + 0.5, 1.5, color);
    r.fill_rounded_rect(cx - 6.5, cy - 0.5, 2.8, 5.8, 1.3, color);
    r.fill_rounded_rect(cx + 3.7, cy - 0.5, 2.8, 5.8, 1.3, color);
}

fn draw_speaker_output_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    // Crisp speaker cabinet with tweeter & woofer
    r.draw_rounded_rect(cx - 4.5, cy - 6.0, 9.0, 12.0, 2.0, 1.4, color);
    r.fill_circle(cx, cy - 2.6, 1.3, color);
    r.draw_circle(cx, cy + 2.2, 2.3, 1.3, color);
}

fn draw_check_icon(r: &NativeRenderer, cx: f32, cy: f32, color: Rgba) {
    let color = r.ink(color);
    r.draw_line(cx - 4.0, cy + 0.2, cx - 1.2, cy + 3.2, 1.8, color);
    r.draw_line(cx - 1.2, cy + 3.2, cx + 4.4, cy - 3.0, 1.8, color);
}

/// What the battery icon and its percentage show.
#[derive(Clone, Copy)]
struct Battery {
    percent: u8,
    plugged: bool,
    /// Plugged in but not taking charge (full, or kept at a charge limit).
    held: bool,
    saver: bool,
}

impl Battery {
    fn of(st: &SystemStats) -> Self {
        Self {
            percent: st.battery_percent,
            plugged: st.is_charging,
            held: st.battery_held,
            saver: st.energy_saver,
        }
    }

    /// Plugged in: amber while it charges, green once full or kept at a charge limit (e.g. 80%
    /// smart charging). On battery: white from 60%, orange from 35%, red below; lime in Energy
    /// saver unless it is that low.
    fn color(self) -> Rgba {
        match self.percent {
            p if self.plugged && (self.held || p >= 100) => Rgba::u8(52, 211, 153, 0.96),
            _ if self.plugged => Rgba::u8(251, 191, 36, 0.96),
            0..=34 => Rgba::u8(248, 113, 113, 0.96),
            _ if self.saver => Rgba::u8(163, 230, 53, 0.96),
            35..=59 => Rgba::u8(251, 146, 60, 0.96),
            _ => Rgba::new(1.0, 1.0, 1.0, 0.92),
        }
    }
}

/// Battery outline filled to its level; over its middle a bolt when plugged in, or a leaf in
/// Energy saver, with a see-through gap around it.
fn draw_battery_icon(r: &NativeRenderer, x: f32, mid_y: f32, s: f32, b: Battery) {
    let k = r.px_scale();
    let snap = |v: f32| (v * k).round() / k;
    let (w, h) = (snap(17.7 * s), snap(10.3 * s));
    let (x, y) = (snap(x), snap(mid_y - h * 0.5));
    let col = r.ink(b.color());

    // The sign as one outline around the centre; `soft` rounds its corners.
    let (pts, soft) = if b.plugged {
        let bolt = [(0.8, -5.15), (-3.0, 0.85), (-0.35, 0.85), (-0.85, 5.15), (3.0, -1.0), (0.35, -1.0)];
        (bolt.map(|(a, b)| (a * 0.87, b * 0.87)).to_vec(), 0.8)
    } else if b.saver {
        // Along its own axis (stem at the left), then turned to point up and right.
        let side = (1..12).map(|i| {
            let t = i as f32 / 12.0;
            (-5.0 + 10.0 * t, -2.9 * (std::f32::consts::PI * t.powf(0.85)).sin())
        });
        let top: Vec<(f32, f32)> = [(-6.9, -0.25), (-5.0, -0.25)].into_iter().chain(side).collect();
        let bottom: Vec<(f32, f32)> = top.iter().rev().map(|&(a, b)| (a, -b)).collect();
        let turn = std::f32::consts::FRAC_1_SQRT_2;
        let pts = top.into_iter().chain([(5.0, 0.0)]).chain(bottom);
        (pts.map(|(a, b)| (((a + b) * turn + 0.5) * 0.8, ((b - a) * turn - 0.5) * 0.8)).collect(), 0.3)
    } else {
        (Vec::new(), 0.0)
    };
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let at = |(a, b): (f32, f32)| (cx + a * s, cy + b * s);
    let pts: Vec<(f32, f32)> = pts.into_iter().map(at).collect();
    let gap = (soft + 0.95) * 2.0 * s;

    let line = 1.15 * s;
    let inner = (x + line, y + line, w - line * 2.0, h - line * 2.0, 2.1 * s);
    r.fill_rounded_rect_cut((x, y, w, h, 3.2 * s), Some(inner), &pts, gap, col.with_alpha(col.a * 0.92));
    r.fill_rounded_rect(x + w + 0.9 * s, y + h * 0.5 - 2.0 * s, 1.7 * s, 4.0 * s, 0.8 * s, col.with_alpha(col.a * 0.88));
    let inset = 2.3 * s;
    let level = ((w - inset * 2.0) * b.percent.min(100) as f32 / 100.0).max(1.7 * s);
    r.fill_rounded_rect_cut((x + inset, y + inset, level, h - inset * 2.0, 1.3 * s), None, &pts, gap, col);
    if pts.is_empty() {
        return;
    }
    // Always white: the battery has a status colour here, which the text colour may clash with.
    let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
    let mut edge = pts.clone();
    edge.push(pts[0]);
    r.fill_polygon(&pts, white);
    r.draw_polyline(&edge, soft * 2.0 * s, white);
    if !b.plugged {
        // The leaf's vein
        r.draw_polyline(&[at((-1.5, 1.5)), at((1.3, -1.3))], 0.8 * s, Rgba::new(0.06, 0.07, 0.09, 0.8));
    }
}

/// Reminder list in the calendar popup: the line of a day, the space above the next one, a
/// reminder, and how fast the list glides after the wheel.
const REM_DAY_H: f32 = 26.0;
const REM_DAY_GAP: f32 = 8.0;
const REM_ROW_H: f32 = 32.0;
const REM_SCROLL_SPEED: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum RemWhat {
    Day,
    Item(usize),
    /// The picked day has no reminders.
    Nothing,
}

#[derive(Clone, Copy, Debug)]
struct RemLine {
    y: f32,
    day: (i32, u32, u32),
    what: RemWhat,
}

/// The cursor heading from a Top Bar pill to its popup: how close it got, and when it last got
/// closer. Leaving the pill diagonally (to a button at the popup's far side) crosses the bar
/// beside the pill, outside the pill and the popup: that used to close the popup at once.
#[derive(Clone, Copy)]
struct HoverAim {
    dist: f32,
    at: Instant,
    /// Where it last got closer.
    x: f32,
    y: f32,
    /// Still over the pill / popup at the last position (the clock starts on leaving).
    inside: bool,
}

impl HoverAim {
    /// Over the pill at (x, y), its popup not out yet (its distance is measured once it is).
    fn on_pill(x: f32, y: f32) -> Self {
        Self {
            dist: f32::MAX,
            at: Instant::now(),
            x,
            y,
            inside: true,
        }
    }
}

/// How long the cursor may sit still (or wander sideways) on its way to a popup.
const AIM_GRACE_MS: u64 = 250;
/// The same while it is over another pill: stopping there means that one is wanted.
const AIM_GRACE_PILL_MS: u64 = 100;
/// "Press again" on the Recycle Bin's Empty button lasts this long.
const BIN_CONFIRM: std::time::Duration = std::time::Duration::from_secs(3);

fn rect_dist(r: RectF, x: f32, y: f32) -> f32 {
    let dx = (r.x - x).max(x - (r.x + r.w)).max(0.0);
    let dy = (r.y - y).max(y - (r.y + r.h)).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

/// One cursor position while a popup `target` hangs under its pill (`pill_top` = the pill's top
/// edge). `inside` = over the pill or the popup: (re)starts the aim. Otherwise the cursor still
/// counts as on its way while it is in the band of the bar right above the popup and keeps
/// getting closer to it; returns until when (the popup closes then if it never arrives).
fn aim_step(
    aim: &mut Option<HoverAim>,
    inside: bool,
    grace_ms: u64,
    pill_top: f32,
    target: RectF,
    x: f32,
    y: f32,
) -> Option<Instant> {
    let now = Instant::now();
    let dist = rect_dist(target, x, y);
    if inside {
        *aim = Some(HoverAim { dist, at: now, x, y, inside: true });
        return None;
    }
    if let Some(a) = aim.as_mut().filter(|a| a.inside) {
        a.inside = false;
        a.at = now;
        // Left the pill from where it sat while the popup came out.
        if a.dist == f32::MAX {
            a.dist = rect_dist(target, a.x, a.y);
        }
    }
    let band = RectF {
        x: target.x - 16.0,
        y: pill_top - 6.0,
        w: target.w + 32.0,
        h: (target.y - pill_top + 8.0).max(0.0),
    };
    let grace = std::time::Duration::from_millis(grace_ms);
    match aim {
        Some(a) if band.contains(x, y) && now.duration_since(a.at) < grace => {
            if dist < a.dist - 0.5 {
                a.dist = dist;
                a.at = now;
                (a.x, a.y) = (x, y);
            } else if (x - a.x).hypot(y - a.y) > 20.0 {
                // Moving on along the bar (sweeping across pills), not toward the popup.
                *aim = None;
                return None;
            }
            Some(a.at + grace)
        }
        _ => {
            *aim = None;
            None
        }
    }
}

fn union_rectf(a: RectF, b: RectF) -> RectF {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    RectF {
        x: x0,
        y: y0,
        w: (a.x + a.w).max(b.x + b.w) - x0,
        h: (a.y + a.h).max(b.y + b.h) - y0,
    }
}

/// The area to repaint when the bar's glass blocks (left, middle, right) go from `old` to `new`:
/// the bar's whole strip only if a side block moved. The middle one, growing into its popup and
/// back frame by frame, takes only its own old and new place, with its curves and shadow.
fn blocks_moved_area(old: &[Option<BarBlock>; 3], new: &[Option<BarBlock>; 3], strip: RectF) -> Option<RectF> {
    let side = (old[0] != new[0] || old[2] != new[2]).then_some(strip);
    let middle = [old[1], new[1]]
        .into_iter()
        .flatten()
        .filter(|_| old[1] != new[1])
        .map(|m| {
            let (x, y, w, h) = m.rounded();
            let out = SOFT_FLARE * m.unit;
            RectF { x: x - out, y, w: w + out * 2.0, h: h + 20.0 }
        });
    side.into_iter().chain(middle).reduce(union_rectf)
}

/// What changed on the bar and must be repainted in this frame and the two after it (the flip
/// chain's other buffer still shows the old).
#[derive(Default)]
struct RepaintArea([Option<RectF>; 3]);

impl RepaintArea {
    fn add(&mut self, area: RectF) {
        for a in &mut self.0 {
            *a = Some(a.map_or(area, |a| union_rectf(a, area)));
        }
    }

    fn pending(&self) -> bool {
        self.0[0].is_some()
    }

    /// The part for this frame.
    fn next_frame(&mut self) -> Option<RectF> {
        let [now, next, last] = self.0;
        self.0 = [next, last, None];
        now
    }
}

/// Circular usage gauge (YASB-style): faint track + arc clockwise from 12 o'clock.
fn draw_usage_ring(r: &NativeRenderer, cx: f32, cy: f32, rad: f32, stroke: f32, frac: f32, col: Rgba) {
    r.draw_circle(cx, cy, rad, stroke, Rgba::new(1.0, 1.0, 1.0, 0.16));
    let f = frac.clamp(0.0, 1.0);
    if f <= 0.005 {
        return;
    }
    if f >= 0.995 {
        r.draw_circle(cx, cy, rad, stroke, col);
        return;
    }
    let n = ((f * 64.0).ceil() as usize).max(2);
    let pts: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * f * (i as f32 / n as f32);
            (cx + rad * a.cos(), cy + rad * a.sin())
        })
        .collect();
    r.draw_polyline(&pts, stroke, col);
}

/// Seconds since the first call: a clock for small looping animations (scan spinner).
fn anim_clock_secs() -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// Top Bar tray popup grid
const TRAY_COLS: usize = 6;
const TRAY_CELL: f32 = 40.0;
/// Tray icon size (DIPs, as Windows' own tray); the Windows tray host resamples icons to it.
const TRAY_ICON_DIP: f32 = 16.0;

const WIFI_MENU_CONNECT: u8 = 0;
const WIFI_MENU_DISCONNECT: u8 = 1;
const WIFI_MENU_PROPERTIES: u8 = 2;
const WIFI_MENU_FORGET: u8 = 3;
const WIFI_MENU_AUTO: u8 = 4;

fn wifi_menu_label(item: u8, lang: Lang) -> &'static str {
    match (item, lang) {
        (WIFI_MENU_CONNECT, Lang::Vi) => "Kết nối",
        (WIFI_MENU_CONNECT, Lang::Zh) => "连接",
        (WIFI_MENU_CONNECT, _) => "Connect",
        (WIFI_MENU_DISCONNECT, Lang::Vi) => "Ngắt kết nối",
        (WIFI_MENU_DISCONNECT, Lang::Zh) => "断开连接",
        (WIFI_MENU_DISCONNECT, _) => "Disconnect",
        (WIFI_MENU_PROPERTIES, Lang::Vi) => "Thuộc tính",
        (WIFI_MENU_PROPERTIES, Lang::Zh) => "属性",
        (WIFI_MENU_PROPERTIES, _) => "Properties",
        (WIFI_MENU_FORGET, Lang::Vi) => "Quên mạng này",
        (WIFI_MENU_FORGET, Lang::Zh) => "忘记此网络",
        (WIFI_MENU_FORGET, _) => "Forget",
        (_, Lang::Vi) => "Tự động kết nối",
        (_, Lang::Zh) => "自动连接",
        _ => "Connect automatically",
    }
}

/// Eye outline (optionally struck through) centered at (cx, cy).
fn draw_eye_icon(r: &NativeRenderer, cx: f32, cy: f32, slashed: bool, col: Rgba) {
    let col = r.ink(col);
    let w = 7.0;
    let top: Vec<(f32, f32)> = (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let x = cx - w + 2.0 * w * t;
            (x, cy - 4.2 * (std::f32::consts::PI * t).sin())
        })
        .collect();
    let bottom: Vec<(f32, f32)> = top.iter().map(|&(x, y)| (x, cy + (cy - y))).collect();
    r.draw_polyline(&top, 1.4, col);
    r.draw_polyline(&bottom, 1.4, col);
    r.fill_circle(cx, cy, 2.1, col);
    if slashed {
        r.draw_line(cx - 6.0, cy + 5.5, cx + 6.0, cy - 5.5, 1.5, col);
    }
}

/// `s` cut to `max` characters with an ellipsis.
fn ellipsize_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Appends a sample to a sparkline history (last 40 points).
fn push_hist(h: &mut Vec<f32>, v: f32) {
    if h.len() >= 40 {
        h.remove(0);
    }
    h.push(v.max(0.0));
}

fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.0} MB", b / (1024.0 * 1024.0))
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{b:.0} B")
    }
}

fn fmt_rate(bps: f64) -> String {
    format!("{}/s", fmt_rate_short(bps))
}

fn fmt_rate_short(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1}M", bps / (1024.0 * 1024.0))
    } else if bps >= 1024.0 {
        format!("{:.0}K", bps / 1024.0)
    } else {
        format!("{bps:.0}B")
    }
}

/// Lit Wi-Fi arcs (0..=3) for a 0-100 signal quality.
fn wifi_bars(signal: u8) -> u8 {
    match signal {
        0 => 0,
        1..=34 => 1,
        35..=66 => 2,
        _ => 3,
    }
}

/// Wi-Fi fan: a dot and three arcs above it, all evenly spaced; `bars` of them lit. (cx, base_y) =
/// the centre the arcs turn around.
fn draw_wifi_icon(r: &NativeRenderer, cx: f32, base_y: f32, s: f32, bars: u8, on: Rgba, off: Rgba) {
    let (on, off) = (r.ink(on), r.ink(off));
    r.fill_circle(cx, base_y - 2.65 * s, 1.6 * s, if bars > 0 { on } else { off });
    for i in 1..=3u8 {
        let rad = (3.4 + 3.3 * i as f32) * s;
        let half = 0.78f32;
        let pts: Vec<(f32, f32)> = (0..=12)
            .map(|k| {
                let a = -std::f32::consts::FRAC_PI_2 - half + 2.0 * half * (k as f32 / 12.0);
                (cx + rad * a.cos(), base_y + rad * a.sin())
            })
            .collect();
        r.draw_polyline(&pts, 1.7 * s, if bars >= i { on } else { off });
    }
}

/// Bluetooth rune centered at (cx, cy).
fn draw_bt_icon(r: &NativeRenderer, cx: f32, cy: f32, s: f32, col: Rgba) {
    let col = r.ink(col);
    let k = s;
    let pts = [
        (cx - 4.0 * k, cy - 3.6 * k),
        (cx + 3.6 * k, cy + 3.2 * k),
        (cx, cy + 7.0 * k),
        (cx, cy - 7.0 * k),
        (cx + 3.6 * k, cy - 3.2 * k),
        (cx - 4.0 * k, cy + 3.6 * k),
    ];
    r.draw_polyline(&pts, 1.6 * s, col);
}

const AMBER: Rgba = Rgba::new(0.98, 0.75, 0.14, 1.0);

/// Text on a plain colour.
fn ink_on(fill: Rgba) -> Rgba {
    if fill.is_dark() {
        Rgba::new(0.97, 0.97, 0.97, 1.0)
    } else {
        Rgba::new(0.04, 0.06, 0.10, 1.0)
    }
}

/// What the pill of a newer version says.
fn update_label(lang: Lang, o: &Offer) -> String {
    let v = &o.version;
    match (o.step, lang) {
        (Step::Waits, Lang::Vi) => format!("Bản {v}"),
        (Step::Waits, Lang::Zh) => format!("新版 {v}"),
        (Step::Waits, Lang::En) => format!("Update {v}"),
        (Step::Comes(p), Lang::Vi) => format!("Đang tải {p}%"),
        (Step::Comes(p), Lang::Zh) => format!("下载中 {p}%"),
        (Step::Comes(p), Lang::En) => format!("Downloading {p}%"),
        (Step::Opens, Lang::Vi) => "Đang mở lại…".to_string(),
        (Step::Opens, Lang::Zh) => "正在重启…".to_string(),
        (Step::Opens, Lang::En) => "Reopening…".to_string(),
        (Step::Failed, Lang::Vi) => "Chưa cập nhật được".to_string(),
        (Step::Failed, Lang::Zh) => "更新失败".to_string(),
        (Step::Failed, Lang::En) => "Update failed".to_string(),
    }
}

/// An arrow down onto a line, 12 DIPs wide at size `s`.
fn draw_update_icon(r: &NativeRenderer, cx: f32, cy: f32, s: f32, col: Rgba) {
    r.draw_line(cx, cy - 6.0 * s, cx, cy + 2.0 * s, 1.8 * s, col);
    r.draw_polyline(&[(cx - 3.5 * s, cy - 1.2 * s), (cx, cy + 2.3 * s), (cx + 3.5 * s, cy - 1.2 * s)], 1.8 * s, col);
    r.draw_line(cx - 5.0 * s, cy + 5.6 * s, cx + 5.0 * s, cy + 5.6 * s, 1.8 * s, col);
}

fn draw_alert_icon(r: &NativeRenderer, cx: f32, cy: f32, s: f32, col: Rgba) {
    r.draw_circle(cx, cy, 6.0 * s, 1.6 * s, col);
    r.draw_line(cx, cy - 3.2 * s, cx, cy + 0.6 * s, 1.8 * s, col);
    r.fill_circle(cx, cy + 3.1 * s, 1.1 * s, col);
}

/// Recycle-bin can centered at (cx, cy).
/// Recycle Bin icon at size `s` (1.0 = 12 DIPs wide).
fn draw_trash_icon(r: &NativeRenderer, cx: f32, cy: f32, s: f32, col: Rgba) {
    let col = r.ink(col);
    let p = |x: f32, y: f32| (cx + x * s, cy + y * s);
    let line = |a: (f32, f32), b: (f32, f32), w: f32| r.draw_line(a.0, a.1, b.0, b.1, w * s, col);
    line(p(-6.0, -4.5), p(6.0, -4.5), 1.6);
    line(p(-2.0, -6.5), p(2.0, -6.5), 1.6);
    r.draw_polyline(&[p(-4.8, -3.0), p(-4.0, 6.5), p(4.0, 6.5), p(4.8, -3.0)], 1.6 * s, col);
    line(p(-1.4, -1.2), p(-1.2, 4.2), 1.2);
    line(p(1.4, -1.2), p(1.2, 4.2), 1.2);
}

/// Sparkline of `vals` in the box; `max` <= 0 scales to the largest value.
#[allow(clippy::too_many_arguments)]
fn draw_sparkline(r: &NativeRenderer, x: f32, y: f32, w: f32, h: f32, vals: &[f32], max: f32, col: Rgba) {
    r.draw_line(x, y + h, x + w, y + h, 1.0, Rgba::new(1.0, 1.0, 1.0, 0.10 * col.a));
    if vals.len() < 2 {
        return;
    }
    let top = if max > 0.0 {
        max
    } else {
        vals.iter().cloned().fold(1.0f32, f32::max)
    };
    let n = vals.len();
    let step = w / 39.0;
    let x0 = x + w - step * (n - 1) as f32;
    let pts: Vec<(f32, f32)> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| (x0 + step * i as f32, y + h - (v / top).clamp(0.0, 1.0) * h))
        .collect();
    let mut poly = pts.clone();
    poly.push((x0 + step * (n - 1) as f32, y + h));
    poly.push((x0, y + h));
    r.fill_polygon(&poly, col.with_alpha(0.18 * col.a));
    r.draw_polyline(&pts, 1.6, col);
}

/// Bar-pill text with a drop shadow 1 and 2 physical pixels below it. Text and shadow are snapped
/// to the pixel grid and offset by WHOLE pixels, so the shadow rasterises exactly like the glyphs
/// and every pill (any font size, any DPI) gets the same solid shadow; white text stays legible on
/// bright album art or bright windows behind the see-through bar.
#[allow(clippy::too_many_arguments)]
fn draw_pill_text(
    r: &mut NativeRenderer,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    family: &str,
    size: f32,
    weight: u16,
    col: Rgba,
    align: TextAlign,
) {
    let k = r.px_scale();
    let py = (y.round() * k).round() / k;
    if r.text_edge == TextEdge::Shadow && !r.ink(col).is_dark() {
        let near = Rgba::new(0.0, 0.0, 0.0, 0.50 * col.a);
        let far = Rgba::new(0.0, 0.0, 0.0, 0.22 * col.a);
        r.draw_text_line(text, x, py + 2.0 / k, w, h, family, size, weight, far, align, false);
        r.draw_text_line(text, x, py + 1.0 / k, w, h, family, size, weight, near, align, false);
    }
    let glow = r.text_edge == TextEdge::Glow;
    r.draw_text_line(text, x, py, w, h, family, size, weight, col, align, glow);
}

/// Draws a clock string with every digit in a fixed-width cell (no jitter as seconds tick),
/// centered in the given box; a trailing " AM"/" PM" is drawn as-is.
#[allow(clippy::too_many_arguments)]
fn draw_tabular_time(
    r: &mut NativeRenderer,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    family: &str,
    size: f32,
    weight: u16,
    col: Rgba,
    digit_w: f32,
    colon_w: f32,
) {
    let (main, suffix) = match text.find(' ') {
        Some(i) => (&text[..i], &text[i..]),
        None => (text, ""),
    };
    let cell = |c: char| if c.is_ascii_digit() { digit_w } else { colon_w };
    let suffix_w = if suffix.is_empty() {
        0.0
    } else {
        r.measure_text_width(suffix, family, size, weight)
    };
    let content_w: f32 = main.chars().map(cell).sum::<f32>() + suffix_w;
    let mut cx = x + ((w - content_w) * 0.5).max(0.0);
    let mut buf = [0u8; 4];
    for c in main.chars() {
        let cw = cell(c);
        draw_pill_text(
            r,
            c.encode_utf8(&mut buf),
            cx,
            y,
            cw,
            h,
            family,
            size,
            weight,
            col,
            TextAlign::Center,
        );
        cx += cw;
    }
    if !suffix.is_empty() {
        draw_pill_text(
            r,
            suffix,
            cx,
            y,
            suffix_w + 4.0,
            h,
            family,
            size,
            weight,
            col,
            TextAlign::Left,
        );
    }
}

/// Local (month, day, weekday 0 = Sunday, hour, minute, second) — plus the year first.
fn local_time_parts() -> (u16, u16, u16, u16, u16, u16, u16) {
    unsafe {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st: SYSTEMTIME = GetLocalTime();
        (
            st.wYear,
            st.wMonth,
            st.wDay,
            st.wDayOfWeek,
            st.wHour,
            st.wMinute,
            st.wSecond,
        )
    }
}

/// Top Bar time pill: `14:05:09` or `2:05:09 PM`.
fn format_bar_time(t: (u16, u16, u16, u16, u16, u16, u16), is24h: bool, secs: bool) -> String {
    let (h, m, s) = (t.4, t.5, t.6.min(59));
    let sec = if secs { format!(":{s:02}") } else { String::new() };
    if is24h {
        format!("{h:02}:{m:02}{sec}")
    } else {
        let suffix = if h >= 12 { "PM" } else { "AM" };
        let h12 = if h.is_multiple_of(12) { 12 } else { h % 12 };
        format!("{h12}:{m:02}{sec} {suffix}")
    }
}

/// `date_format` settings, in the order the settings panel lists them.
const DATE_FORMATS: [&str; 3] = ["dmy", "ymd", "weekday"];

/// Top Bar date pill in the chosen format (`wday` 0 = Sunday).
fn bar_date_text(fmt: &str, lang: Lang, wday: u16, day: u16, month: u16, year: u16) -> String {
    match fmt {
        "ymd" => format!("{year:04}-{month:02}-{day:02}"),
        "weekday" => {
            const EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const VI: [&str; 7] = ["CN", "T2", "T3", "T4", "T5", "T6", "T7"];
            const ZH: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
            let names = match lang {
                Lang::En => EN,
                Lang::Vi => VI,
                Lang::Zh => ZH,
            };
            format!("{}, {day:02}-{month:02}", names[(wday as usize).min(6)])
        }
        _ => format_bar_date(day, month, year),
    }
}

/// Top Bar date pill: `dd-mm-yyyy`.
fn format_bar_date(day: u16, month: u16, year: u16) -> String {
    format!("{day:02}-{month:02}-{year:04}")
}

/// Day of week (0 = Sunday) of a Gregorian date (Sakamoto).
fn weekday_of(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month.clamp(1, 12) as usize;
    let y = if m < 3 { year - 1 } else { year };
    ((y + y / 4 - y / 100 + y / 400 + T[m - 1] + day as i32).rem_euclid(7)) as u32
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap {
                29
            } else {
                28
            }
        }
    }
}

/// Calendar popup header (`December 2026` / `Tháng 12, 2026` / `2026年12月`).
fn calendar_month_title(lang: Lang, year: i32, month: u32) -> String {
    const EN: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let m = month.clamp(1, 12);
    match lang {
        Lang::Vi => format!("Tháng {m}, {year}"),
        Lang::Zh => format!("{year}年{m}月"),
        Lang::En => format!("{} {year}", EN[m as usize - 1]),
    }
}

/// Calendar popup subtitle: today's weekday + `dd-mm-yyyy`.
fn load_reminders() -> Vec<crate::reminders::Reminder> {
    let mut list = crate::reminders::load();
    keep_current(&mut list);
    list.sort_by_key(|r| r.stamp());
    list
}

fn keep_current(list: &mut Vec<crate::reminders::Reminder>) {
    let t = local_time_parts();
    let today = crate::reminders::day_number(t.0 as i32, t.1 as u32, t.2 as u32);
    list.retain(|r| r.is_current(today));
}

/// "today", "18/12" or "18 Dec" for the reminder preview line.
fn day_line_short(lang: Lang, day: Option<(u32, u32)>) -> String {
    match day {
        None => match lang {
            Lang::Vi => "hôm nay".to_string(),
            Lang::Zh => "今天".to_string(),
            _ => "today".to_string(),
        },
        // Read as month/day in some countries: the name of the month leaves no doubt.
        Some((d, m)) if lang == Lang::En => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            format!("{d} {}", MONTHS[(m.clamp(1, 12) - 1) as usize])
        }
        Some((d, m)) => format!("{d:02}/{m:02}"),
    }
}

fn calendar_today_line(lang: Lang, wday: u16, day: u16, month: u16, year: u16) -> String {
    const EN: [&str; 7] = [
        "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
    ];
    const VI: [&str; 7] = [
        "Chủ Nhật", "Thứ Hai", "Thứ Ba", "Thứ Tư", "Thứ Năm", "Thứ Sáu", "Thứ Bảy",
    ];
    const ZH: [&str; 7] = ["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"];
    let wd = (wday as usize).min(6);
    let name = match lang {
        Lang::Vi => VI[wd],
        Lang::Zh => ZH[wd],
        Lang::En => EN[wd],
    };
    format!("{name}, {}", format_bar_date(day, month, year))
}

/// Calendar column headers, Monday first.
fn calendar_weekday_labels(lang: Lang) -> [&'static str; 7] {
    match lang {
        Lang::Vi => ["T2", "T3", "T4", "T5", "T6", "T7", "CN"],
        Lang::Zh => ["一", "二", "三", "四", "五", "六", "日"],
        Lang::En => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
    }
}

fn format_clock_now(is24h: bool) -> String {
    let (h, m) = unsafe {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let st: SYSTEMTIME = GetLocalTime();
        (st.wHour, st.wMinute)
    };
    if is24h {
        format!("{h:02}:{m:02}")
    } else {
        let suffix = if h >= 12 { "PM" } else { "AM" };
        let h12 = if h.is_multiple_of(12) { 12 } else { h % 12 };
        format!("{h12}:{m:02} {suffix}")
    }
}

fn hash_measure_sig(text: &str, family: &str, size: f32, weight: u16) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    0xffu8.hash(&mut h);
    family.hash(&mut h);
    (size * 10.0).round().to_bits().hash(&mut h);
    weight.hash(&mut h);
    h.finish()
}

fn format_duration_buf(secs: f64, buf: &mut [u8; 16]) -> &str {
    use std::io::Write;
    let total = if !secs.is_finite() || secs < 0.0 {
        0u64
    } else {
        secs.floor() as u64
    };
    let m = total / 60;
    let s = total % 60;
    let mut cur = std::io::Cursor::new(&mut buf[..]);
    let _ = write!(cur, "{m}:{s:02}");
    let len = cur.position() as usize;
    std::str::from_utf8(&buf[..len]).unwrap_or("0:00")
}

/// Smooth Apple Music-style ping-pong horizontal scroll offset (pause -> glide left -> pause -> glide back).
/// Rest at the start before the first sweep of `ping_pong_offset`.
const PING_PONG_PAUSE_START: f32 = 1.3;

/// Short rest before a marquee's first sweep (the popup title and the Top Bar title).
const MARQUEE_FIRST_REST: f32 = 0.5;

/// Like `ping_pong_offset`, but the first sweep starts after only `MARQUEE_FIRST_REST`.
fn ping_pong_offset_now(elapsed: f32, overflow: f32, speed: f32) -> f32 {
    ping_pong_offset(
        elapsed + (PING_PONG_PAUSE_START - MARQUEE_FIRST_REST),
        overflow,
        speed,
    )
}

fn ping_pong_offset(elapsed: f32, overflow: f32, speed: f32) -> f32 {
    if overflow <= 0.5 || speed <= 1.0 {
        return 0.0;
    }
    let pause_start = PING_PONG_PAUSE_START;
    let pause_end = 1.1;
    let travel = (overflow / speed).max(0.4);
    let period = pause_start + travel + pause_end + travel;
    let t = elapsed.rem_euclid(period);
    if t < pause_start {
        0.0
    } else if t < pause_start + travel {
        let p = ((t - pause_start) / travel).clamp(0.0, 1.0);
        // Smoothstep S-curve for gentle acceleration/deceleration at ends
        let s = p * p * (3.0 - 2.0 * p);
        overflow * s
    } else if t < pause_start + travel + pause_end {
        overflow
    } else {
        let p = ((t - pause_start - travel - pause_end) / travel).clamp(0.0, 1.0);
        let s = p * p * (3.0 - 2.0 * p);
        overflow * (1.0 - s)
    }
}

/// Zero-allocation Spotify-style balanced 2-line split at natural word/comma/parenthesis boundaries
/// (visual wrapping ONLY — keeps the exact same LRC timestamp so sync never drifts!).
fn split_balanced_two_lines(text: &str) -> Option<(&str, &str)> {
    let trimmed = text.trim();
    let total_chars = trimmed.chars().count();
    if total_chars < 14 {
        return None;
    }
    let mid = total_chars as f32 * 0.5;
    let mut best_byte: Option<usize> = None;
    let mut best_score = f32::INFINITY;

    let mut char_idx = 0usize;
    let mut prev_char = '\0';
    let mut iter = trimmed.char_indices().peekable();
    while let Some((byte_idx, ch)) = iter.next() {
        if ch == ' ' && char_idx >= 3 && total_chars.saturating_sub(char_idx) >= 3 {
            let next_char = iter.peek().map(|&(_, c)| c).unwrap_or('\0');
            let dist = (char_idx as f32 - mid).abs();
            // Prefer splitting naturally after ','/';'/'!'/'?' or right before '(' (e.g. ad-lib parentheticals!)
            let bonus = if prev_char == ','
                || prev_char == ';'
                || prev_char == '!'
                || prev_char == '?'
                || next_char == '('
            {
                4.5
            } else {
                0.0
            };
            let score = dist - bonus;
            if score < best_score {
                best_score = score;
                best_byte = Some(byte_idx);
            }
        }
        prev_char = ch;
        char_idx += 1;
    }

    let split_at = best_byte?;
    let a = trimmed[..split_at].trim();
    let b = trimmed[split_at..].trim();
    if a.is_empty() || b.is_empty() {
        None
    } else {
        Some((a, b))
    }
}

/// Zero-allocation Spotify-style balanced 3-line split at natural word/comma/parenthesis boundaries
/// for extra-long sentences (e.g. > 2 lines at column width) so pill width stays sleek without wide side gaps!
fn split_balanced_three_lines(text: &str) -> Option<(&str, &str, &str)> {
    let trimmed = text.trim();
    let total_chars = trimmed.chars().count();
    if total_chars < 24 {
        return None;
    }
    let target1 = total_chars as f32 / 3.0;
    let mut best_byte1: Option<usize> = None;
    let mut best_score1 = f32::INFINITY;

    let mut char_idx = 0usize;
    let mut prev_char = '\0';
    let mut iter = trimmed.char_indices().peekable();
    while let Some((byte_idx, ch)) = iter.next() {
        if ch == ' ' && char_idx >= 4 && total_chars.saturating_sub(char_idx) >= 12 {
            let next_char = iter.peek().map(|&(_, c)| c).unwrap_or('\0');
            let dist = (char_idx as f32 - target1).abs();
            let bonus = if prev_char == ','
                || prev_char == ';'
                || prev_char == '!'
                || prev_char == '?'
                || next_char == '('
            {
                4.5
            } else {
                0.0
            };
            let score = dist - bonus;
            if score < best_score1 {
                best_score1 = score;
                best_byte1 = Some(byte_idx);
            }
        }
        prev_char = ch;
        char_idx += 1;
    }

    let s1 = best_byte1?;
    let first = trimmed[..s1].trim();
    let rest = trimmed[s1..].trim();
    let (second, third) = split_balanced_two_lines(rest)?;
    if first.is_empty() || second.is_empty() || third.is_empty() {
        None
    } else {
        Some((first, second, third))
    }
}

/// Wraps a lyric sentence into 1, 2, or 3 balanced sub-lines against `wrap_w` (ZERO heap allocs!).
fn wrap_lyric_lines<'a>(
    r: &mut NativeRenderer,
    text: &'a str,
    wrap_w: f32,
    family: &str,
    size: f32,
    weight: u16,
) -> ([&'a str; 3], usize) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (["", "", ""], 0);
    }
    let full_w = r.measure_text_width(trimmed, family, size, weight);
    if full_w <= wrap_w + 1.0 {
        return ([trimmed, "", ""], 1);
    }
    if let Some((a, b)) = split_balanced_two_lines(trimmed) {
        let wa = r.measure_text_width(a, family, size, weight);
        let wb = r.measure_text_width(b, family, size, weight);
        if wa.max(wb) <= wrap_w + 8.0 {
            return ([a, b, ""], 2);
        }
        if let Some((x, y, z)) = split_balanced_three_lines(trimmed) {
            return ([x, y, z], 3);
        }
        return ([a, b, ""], 2);
    }
    ([trimmed, "", ""], 1)
}

/// Greedy word-wrapping (1..=3 sub-lines) that fills each line naturally up to `wrap_w`
/// — matches Spotify's left/right lyric layout with ZERO wasted empty space on the trailing edge!
fn wrap_lyric_greedy<'a>(
    r: &mut NativeRenderer,
    text: &'a str,
    wrap_w: f32,
    family: &str,
    size: f32,
    weight: u16,
) -> ([&'a str; 3], usize) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (["", "", ""], 0);
    }
    if r.measure_text_width(trimmed, family, size, weight) <= wrap_w + 1.0 {
        return ([trimmed, "", ""], 1);
    }

    let mut out = ["", "", ""];
    let mut rem = trimmed;
    let mut count = 0usize;

    while !rem.is_empty() && count < 3 {
        if count == 2 || r.measure_text_width(rem, family, size, weight) <= wrap_w + 1.0 {
            out[count] = rem;
            count += 1;
            break;
        }
        // Greedily pick the longest prefix ending at a space that fits within `wrap_w`
        let mut best_end: Option<usize> = None;
        for (byte_idx, ch) in rem.char_indices() {
            if ch == ' ' && byte_idx > 0 {
                let candidate = rem[..byte_idx].trim_end();
                if !candidate.is_empty() {
                    if r.measure_text_width(candidate, family, size, weight) <= wrap_w + 1.0 {
                        best_end = Some(byte_idx);
                    } else {
                        break;
                    }
                }
            }
        }
        let split_at = best_end.or_else(|| rem.find(' '));
        if let Some(idx) = split_at {
            let line = rem[..idx].trim();
            let tail = rem[idx..].trim();
            if line.is_empty() || tail.is_empty() {
                out[count] = rem;
                count += 1;
                break;
            }
            out[count] = line;
            count += 1;
            rem = tail;
        } else {
            out[count] = rem;
            count += 1;
            break;
        }
    }
    (out, count)
}

/// Alignment-aware lyric wrapper:
/// - `Center`: symmetrical balanced 1 / 2 / 3-line splits
/// - `Left` / `Right`: Spotify-style greedy word-wrap filling each line cleanly without empty side gaps!
fn wrap_lyric_for_align<'a>(
    r: &mut NativeRenderer,
    text: &'a str,
    wrap_w: f32,
    family: &str,
    size: f32,
    weight: u16,
    align: TextAlign,
) -> ([&'a str; 3], usize) {
    match align {
        TextAlign::Center => wrap_lyric_lines(r, text, wrap_w, family, size, weight),
        TextAlign::Left | TextAlign::Right => {
            wrap_lyric_greedy(r, text, wrap_w, family, size, weight)
        }
    }
}

/// Chromium Blink `ScoreLineBreaker` + `ParagraphLineBreaker` DP optimal lyric line wrapper:
/// - Minimizes squared raggedness `(target_w - line_w)^2` across 1..=3 lines so every line is
///   compact & visually balanced (zero lopsided half-empty trailing space!)
/// - Applies Chromium's `kOrphansPenalty` (`12_000`) to prevent stranding a lonely 1-word orphan
/// - Prefers natural musical breaks after `,` / `;` / `!` / `?` or before `(`
/// - Runs ONCE per sentence change and caches pre-measured widths -> ZERO per-frame DirectWrite allocs!
fn measure_space_width(r: &mut NativeRenderer, family: &str, size: f32, weight: u16) -> f32 {
    (r.measure_text_width("a a", family, size, weight)
        - r.measure_text_width("aa", family, size, weight))
    .max(size * 0.24)
}

/// Top Bar: a lyric line that would wrap into 3+ lines is put on 2 lines as wide as the room, its
/// text smaller step by step (down to 70%) until it fits; still too long, the second line ends in "…".
fn wrap_lyric_two_lines(r: &mut NativeRenderer, text: &str, w: f32, family: &str, size: f32, weight: u16) -> WrappedBlock {
    let mut fit = 1.0;
    let mut blk = score_wrap_lyric_dp(r, text, w, w, family, size, weight);
    while blk.lines.len() > 2 && fit > 0.71 {
        fit -= 0.06;
        blk = score_wrap_lyric_dp(r, text, w, w, family, size * fit, weight);
    }
    if blk.lines.len() > 2 {
        let sz = blk.fit_sz;
        let mut second: Vec<&str> = blk.lines[1..].iter().flat_map(|l| l.split_whitespace()).collect();
        let mut last = format!("{}…", second.join(" "));
        while second.len() > 1 && r.measure_text_width(&last, family, sz, weight) > w {
            second.pop();
            last = format!("{}…", second.join(" "));
        }
        let lw = r.measure_text_width(&last, family, sz, weight);
        blk.lines.truncate(1);
        blk.widths.truncate(1);
        blk.lines.push(last);
        blk.widths.push(lw.min(w));
    }
    blk
}

fn score_wrap_lyric_dp(
    r: &mut NativeRenderer,
    text: &str,
    max_col_w: f32,
    max_fit_w: f32,
    family: &str,
    size: f32,
    weight: u16,
) -> WrappedBlock {
    let sp = measure_space_width(r, family, size, weight);
    score_wrap_lyric_dp_with_space(r, text, max_col_w, max_fit_w, family, size, weight, sp)
}

#[allow(clippy::too_many_arguments)]
fn score_wrap_lyric_dp_with_space(
    r: &mut NativeRenderer,
    text: &str,
    max_col_w: f32,
    max_fit_w: f32,
    family: &str,
    size: f32,
    weight: u16,
    sp: f32,
) -> WrappedBlock {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return WrappedBlock::default();
    }
    let full_w = r.measure_text_width(trimmed, family, size, weight).ceil();
    if full_w <= max_col_w + 1.0 {
        let fit_sz = if full_w > max_fit_w - 2.0 {
            (size * ((max_fit_w - 2.0) / full_w)).max(9.0).min(size)
        } else {
            size
        };
        let eff_w = if (fit_sz - size).abs() > 0.05 {
            r.measure_text_width(trimmed, family, fit_sz, weight).ceil()
        } else {
            full_w
        };
        return WrappedBlock {
            lines: vec![trimmed.to_string()],
            widths: vec![eff_w],
            fit_sz,
        };
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let m = words.len();
    if m <= 1 {
        let fit_sz = if full_w > max_fit_w - 2.0 {
            (size * ((max_fit_w - 2.0) / full_w)).max(9.0).min(size)
        } else {
            size
        };
        let eff_w = r.measure_text_width(trimmed, family, fit_sz, weight).ceil();
        return WrappedBlock {
            lines: vec![trimmed.to_string()],
            widths: vec![eff_w],
            fit_sz,
        };
    }

    let mut ww: Vec<f32> = Vec::with_capacity(m);
    for &w in &words {
        ww.push(r.measure_text_width(w, family, size, weight));
    }

    // Prefix sum of word widths for O(1) span width queries
    let mut pref: Vec<f32> = Vec::with_capacity(m + 1);
    pref.push(0.0);
    for &w in &ww {
        pref.push(pref.last().copied().unwrap_or(0.0) + w);
    }
    let span_w = |i: usize, j: usize| -> f32 {
        if j <= i {
            0.0
        } else {
            (pref[j] - pref[i]) + sp * ((j - i - 1) as f32)
        }
    };

    let total_w = span_w(0, m);
    let stride = m + 1;
    let max_k = 4.min(m).max(2);
    let mut dp = vec![f32::INFINITY; (max_k + 1) * stride];
    let mut prev = vec![0usize; (max_k + 1) * stride];

    let mut run_dp = |n_lines: usize| -> Vec<(usize, usize)> {
        let target_w = (total_w / n_lines as f32).clamp(max_col_w * 0.45, max_col_w);
        dp[..(n_lines + 1) * stride].fill(f32::INFINITY);
        dp[0] = 0.0;

        for k in 1..=n_lines {
            let row = k * stride;
            let prev_row = (k - 1) * stride;
            for j in k..=m {
                if k == n_lines && j != m {
                    continue;
                }
                for i in (k - 1)..j {
                    let base = dp[prev_row + i];
                    if !base.is_finite() {
                        continue;
                    }
                    let lw = span_w(i, j);
                    let mut penalty = 0.0f32;
                    if lw > max_col_w + 3.0 && (j - i) > 1 {
                        let over = lw - max_col_w;
                        penalty += 50_000.0 + over * over * 50.0;
                    }
                    let diff = target_w - lw;
                    penalty += diff * diff;
                    if k == n_lines && j == m && (j - i) == 1 && m >= 4 && lw < target_w * 0.48 {
                        penalty += 12_000.0;
                    }
                    if j < m {
                        let last_ch = words[j - 1].chars().last().unwrap_or('\0');
                        let next_ch = words[j].chars().next().unwrap_or('\0');
                        if matches!(last_ch, ',' | ';' | '!' | '?') || next_ch == '(' {
                            penalty -= 400.0;
                        }
                    }
                    let total = base + penalty;
                    if total < dp[row + j] {
                        dp[row + j] = total;
                        prev[row + j] = i;
                    }
                }
            }
        }

        let mut bounds: Vec<(usize, usize)> = Vec::with_capacity(n_lines);
        let mut cur = m;
        for k in (1..=n_lines).rev() {
            let start = prev[k * stride + cur];
            bounds.push((start, cur));
            cur = start;
        }
        bounds.reverse();
        bounds
    };

    let mut lines: Vec<String> = Vec::new();
    let mut widths: Vec<f32> = Vec::new();
    let mut widest = 0.0f32;

    for k_try in 2..=max_k {
        let bounds = run_dp(k_try);
        let mut cand_lines: Vec<String> = Vec::with_capacity(bounds.len());
        let mut cand_widths: Vec<f32> = Vec::with_capacity(bounds.len());
        let mut cand_widest = 0.0f32;
        for (s_i, e_i) in bounds {
            if s_i < e_i {
                let line = words[s_i..e_i].join(" ");
                let lw = r.measure_text_width(&line, family, size, weight).ceil();
                if lw > cand_widest {
                    cand_widest = lw;
                }
                cand_lines.push(line);
                cand_widths.push(lw);
            }
        }
        lines = cand_lines;
        widths = cand_widths;
        widest = cand_widest;
        if widest <= max_col_w + 3.0 {
            break;
        }
    }

    let fit_sz = if widest > max_fit_w - 2.0 && widest > 1.0 {
        (size * ((max_fit_w - 2.0) / widest)).max(9.0).min(size)
    } else {
        size
    };
    if (fit_sz - size).abs() > 0.05 {
        for (line, w_slot) in lines.iter().zip(widths.iter_mut()) {
            *w_slot = r.measure_text_width(line, family, fit_sz, weight).ceil();
        }
    }

    WrappedBlock {
        lines,
        widths,
        fit_sz,
    }
}

/// Text lines of a notification (shared by the Island banner and the Top Bar chip).
fn notif_text_lines(notif: &NotifBanner, lang: Lang) -> (String, String) {
    if notif.unread_count > 0 {
        let msg = match lang {
            Lang::Vi => format!("{} thông báo mới", notif.unread_count),
            Lang::Zh => format!("{} 条新通知", notif.unread_count),
            Lang::En => {
                if notif.unread_count == 1 {
                    "1 new notification".to_string()
                } else {
                    format!("{} new notifications", notif.unread_count)
                }
            }
        };
        (msg, notif.title.clone())
    } else if notif.body.is_empty() {
        (notif.title.clone(), notif.app_name.clone())
    } else {
        (notif.title.clone(), notif.body.clone())
    }
}

/// Draws a pre-wrapped `WrappedBlock` with ZERO DirectWrite measuring or allocations per frame!
#[allow(clippy::too_many_arguments)]
fn draw_wrapped_block(
    r: &mut NativeRenderer,
    block: &WrappedBlock,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    family: &str,
    weight: u16,
    color: Rgba,
    align: TextAlign,
    crisp: bool,
) {
    let count = block.lines.len();
    if count == 0 || w <= 2.0 || color.a <= 0.01 {
        return;
    }
    let sz = block.fit_sz;
    let draw_line = |r: &mut NativeRenderer, line: &str, lw: f32, dy: f32, dh: f32| {
        let box_w = w.max(lw + 16.0);
        let draw_x = match align {
            TextAlign::Left => x,
            TextAlign::Right => x + w - box_w,
            TextAlign::Center => x - (box_w - w) * 0.5,
        };
        r.draw_text_line(
            line,
            draw_x,
            dy,
            box_w,
            dh,
            family,
            sz,
            weight,
            color,
            align,
            crisp,
        );
    };
    if count == 1 {
        draw_line(r, &block.lines[0], block.widths[0], y, h);
    } else {
        let line_h = (sz * 1.15).max(12.0);
        let top = y + (h - line_h * count as f32) * 0.5;
        // Each line is vertically centered in its box; grow the box evenly above/below so the
        // text stays in place but descenders (g, y), stacked diacritics and the crisp shadow
        // are not clipped by the line-height box.
        let ext = (sz * 0.35).ceil();
        for (i, (line, &lw)) in block.lines.iter().zip(block.widths.iter()).enumerate() {
            draw_line(r, line, lw, top + line_h * i as f32 - ext, line_h + ext * 2.0);
        }
    }
}

/// Draws a sequential line-by-line karaoke highlight overlay across a wrapped lyric block:
/// sweeps sub-line 0 left-to-right from 0%→100% FIRST, then sub-line 1, then sub-line 2...
#[allow(clippy::too_many_arguments)]
fn draw_wrapped_block_karaoke(
    r: &mut NativeRenderer,
    block: &WrappedBlock,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    family: &str,
    weight: u16,
    color: Rgba,
    align: TextAlign,
    crisp: bool,
    progress: f32,
) {
    let count = block.lines.len();
    if count == 0 || w <= 2.0 || color.a <= 0.01 {
        return;
    }
    let sz = block.fit_sz;
    let total_w: f32 = block
        .widths
        .iter()
        .copied()
        .map(|lw| lw.min(w).max(1.0))
        .sum();
    if total_w <= 1.0 {
        return;
    }
    let mut rem = total_w * progress.clamp(0.0, 1.0);
    let line_h = if count == 1 {
        h
    } else {
        (sz * 1.15).max(12.0)
    };
    let top = if count == 1 {
        y
    } else {
        y + (h - line_h * count as f32) * 0.5
    };

    for (i, (line, &raw_lw)) in block.lines.iter().zip(block.widths.iter()).enumerate() {
        let lw = raw_lw.min(w).max(1.0);
        let sub_lit = rem.clamp(0.0, lw);
        rem = (rem - lw).max(0.0);
        if sub_lit <= 0.5 {
            break;
        }
        let dy = if count == 1 {
            y
        } else {
            top + line_h * i as f32
        };
        let box_w = w.max(raw_lw + 16.0);
        let draw_x = match align {
            TextAlign::Left => x,
            TextAlign::Right => x + w - box_w,
            TextAlign::Center => x - (box_w - w) * 0.5,
        };
        let line_left = match align {
            TextAlign::Left => x,
            TextAlign::Right => x + (w - lw).max(0.0),
            TextAlign::Center => x + ((w - lw) * 0.5).max(0.0),
        };
        let clip_y = if count == 1 { dy + 1.0 } else { dy - 1.5 };
        let clip_h = if count == 1 {
            (line_h - 2.0).max(1.0)
        } else {
            line_h + 3.0
        };
        r.push_rect_clip(line_left, clip_y, sub_lit, clip_h);
        r.draw_text(
            line,
            draw_x,
            dy,
            box_w,
            line_h,
            family,
            sz,
            weight,
            color,
            align,
            crisp,
        );
        r.pop_rect_clip();
    }
}

fn wrap_lyric_to_block(
    r: &mut NativeRenderer,
    text: &str,
    max_w: f32,
    family: &str,
    size: f32,
    weight: u16,
    align: TextAlign,
) -> WrappedBlock {
    if text.trim().is_empty() || max_w <= 2.0 {
        return WrappedBlock::default();
    }
    let max_fit = max_w.max(20.0);
    let (parts, count) =
        wrap_lyric_for_align(r, text, (max_fit - 2.0).max(20.0), family, size, weight, align);
    if count == 0 {
        return WrappedBlock::default();
    }
    let mut widths = Vec::with_capacity(count);
    let mut widest = 0.0f32;
    for part in parts.iter().take(count) {
        let pw = r.measure_text_width(part, family, size, weight).ceil();
        if pw > widest {
            widest = pw;
        }
        widths.push(pw);
    }
    let fit_sz = if widest > max_fit - 2.0 && widest > 1.0 {
        (size * ((max_fit - 2.0) / widest)).max(9.0).min(size)
    } else {
        size
    };
    if (fit_sz - size).abs() > 0.05 {
        for (part, slot) in parts.iter().take(count).zip(widths.iter_mut()) {
            *slot = r.measure_text_width(part, family, fit_sz, weight).ceil();
        }
    }
    WrappedBlock {
        lines: parts.iter().take(count).map(|s| (*s).to_string()).collect(),
        widths,
        fit_sz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pill_changing_while_a_popup_opens_is_repainted_for_three_frames_only() {
        let popup = RectF { x: 600.0, y: 0.0, w: 500.0, h: 300.0 };
        let pill = RectF { x: 0.0, y: 0.0, w: 90.0, h: 30.0 };
        let mut area = RepaintArea::default();
        area.add(pill);
        for frame in 0..6 {
            // The popup moves in every frame.
            area.add(popup);
            let got = area.next_frame().unwrap();
            assert_eq!(got.x, if frame < 3 { 0.0 } else { 600.0 }, "frame {frame}");
        }
        assert!(area.pending() && area.next_frame().is_some());
        assert!(area.pending() && area.next_frame().is_some());
        assert!(!area.pending() && area.next_frame().is_none());
    }

    #[test]
    fn bar_date_and_time_formats() {
        assert_eq!(format_bar_date(9, 12, 2026), "09-12-2026");
        assert_eq!(weekday_of(2026, 12, 9), 3);
        assert_eq!(weekday_of(2024, 2, 29), 4);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(format_bar_time((2026, 12, 9, 3, 14, 5, 9), true, true), "14:05:09");
        assert_eq!(format_bar_time((2026, 12, 9, 3, 14, 5, 9), false, false), "2:05 PM");
        assert_eq!(bar_date_text("dmy", Lang::Vi, 3, 9, 12, 2026), "09-12-2026");
        assert_eq!(bar_date_text("ymd", Lang::Vi, 3, 9, 12, 2026), "2026-12-09");
        assert_eq!(bar_date_text("weekday", Lang::Vi, 3, 9, 12, 2026), "T4, 09-12");
        assert_eq!(bar_date_text("weekday", Lang::En, 0, 13, 12, 2026), "Sun, 13-12");
        assert_eq!(format_bar_time((2026, 12, 9, 3, 0, 5, 9), false, true), "12:05:09 AM");
    }

    #[test]
    fn notif_card_waits_while_a_popup_covers_it() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 8,
            total_ram_gb: 16.0,
            app_ram_mb: 12.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.bar_mode = true;
        ui.on_notification(NotifBanner::default());
        ui.notif_home = Some(RectF { x: 500.0, y: 40.0, w: 200.0, h: 60.0 });
        ui.tick(0.016);
        assert!(ui.notif_chip_visible());
        ui.bar_pop = Some(BarPop::Bluetooth);
        ui.pop_open = true;
        ui.pop_t = 1.0;
        // A popup beside the card leaves it alone.
        ui.pop_rect = Some(RectF { x: 100.0, y: 40.0, w: 300.0, h: 140.0 });
        ui.tick(0.016);
        assert!(ui.notif_chip_visible());
        ui.pop_rect = Some(RectF { x: 400.0, y: 40.0, w: 300.0, h: 140.0 });
        ui.tick(0.016);
        assert!(!ui.notif_chip_visible() && ui.active_notif.is_some());
        // Its time runs out meanwhile: it is kept, and shown once the popup is gone.
        ui.notif_until = Some(Instant::now());
        ui.tick(0.016);
        assert!(ui.active_notif.is_some());
        ui.pop_rect = None;
        ui.tick(0.016);
        assert!(ui.notif_chip_visible());
    }

    #[test]
    fn bluetooth_auto_lyrics_offset_switches_automatically() {
        let cfg = AppConfig {
            lyrics_offset_secs: -0.1,
            lyrics_bt_offset_secs: 0.25,
            auto_bt_lyrics_offset: true,
            ..Default::default()
        };
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(cfg, hw);
        ui.audio_devices = vec![
            AudioDevice {
                id: "wired".to_string(),
                name: "Speakers (Realtek)".to_string(),
                is_default: true,
                is_headphone: false,
                is_bluetooth: false,
            },
            AudioDevice {
                id: "bt".to_string(),
                name: "AirPods Pro Stereo".to_string(),
                is_default: false,
                is_headphone: true,
                is_bluetooth: true,
            },
        ];
        assert!((ui.effective_lyrics_offset() - (-0.1)).abs() < 1e-4);

        ui.audio_devices[0].is_default = false;
        ui.audio_devices[1].is_default = true;
        assert!((ui.effective_lyrics_offset() - 0.25).abs() < 1e-4);

        ui.config.auto_bt_lyrics_offset = false;
        assert!((ui.effective_lyrics_offset() - (-0.1)).abs() < 1e-4);
    }

    #[test]
    fn audio_read_behind_an_opening_popup_redraws_only_what_changed() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let device = |id: &str| AudioDevice {
            id: id.to_string(),
            name: id.to_string(),
            is_default: true,
            is_headphone: false,
            is_bluetooth: false,
        };
        let read = AudioRead {
            outputs: vec![device("speakers")],
            inputs: vec![device("mic")],
            mic: Some(VolumeState { level: 40, muted: false }),
        };
        ui.dirty = false;
        ui.on_audio_read(read.clone());
        assert!(ui.dirty, "new devices are shown");
        assert_eq!(ui.audio_devices, read.outputs);
        assert_eq!(ui.audio_inputs, read.inputs);
        assert_eq!(ui.mic, read.mic);

        ui.dirty = false;
        ui.on_audio_read(read);
        assert!(!ui.dirty, "the same devices again cost no frame");
    }

    #[test]
    fn file_shelf_dedups_and_caps_at_twelve() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let paths: Vec<String> = (0..15).map(|i| format!("C:\\tmp\\file_{i}.txt")).collect();
        let fx = ui.on_files_dropped(paths);
        assert!(!fx.is_empty());
        assert_eq!(ui.config.pinned_files.len(), 12);
        assert_eq!(ui.expanded_panel, ExpandedPanel::Shelf);
        assert!(ui.expanded);
        // Duplicate drop does not add a second copy
        let fx_dup = ui.on_files_dropped(vec!["c:\\tmp\\FILE_14.TXT".to_string()]);
        assert!(fx_dup.is_empty());
        assert_eq!(ui.config.pinned_files.len(), 12);
    }

    #[test]
    fn hidden_window_neither_animates_nor_listens_to_the_music() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.config.show_lyrics = false;
        ui.config.visualizer_style = "bars".to_string();
        ui.media.has_session = true;
        ui.media.is_playing = true;
        let (tw, th, tr) = ui.target_size();
        (ui.cur_w, ui.cur_h, ui.cur_r) = (tw, th, tr);
        ui.cur_x = ui.target_x(tw);
        assert!(ui.is_animating() && ui.wants_live_spectrum());
        ui.on_screen = false;
        assert!(!ui.is_animating() && !ui.wants_live_spectrum());
        // What was moving when it was hidden still comes to rest, so it isn't seen moving later.
        ui.cur_w = tw + 40.0;
        assert!(ui.is_animating());
    }

    #[test]
    fn shown_again_the_island_has_its_new_width_at_once() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 8,
            total_ram_gb: 16.0,
            app_ram_mb: 12.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.idle_measured_w = 200.0;
        for _ in 0..200 {
            ui.tick(0.02);
        }
        ui.set_on_screen(false);
        ui.set_on_screen(true);
        ui.idle_measured_w = 330.0;
        ui.place_when_shown_again();
        assert_eq!((ui.cur_w, ui.capsule_rect.w, ui.block_step(0.01)), (330.0, 330.0, 1.0));
        // Drawn once, it glides as always.
        ui.shown_again = false;
        assert!(ui.block_step(0.01) < 0.5);
        ui.idle_measured_w = 200.0;
        ui.place_when_shown_again();
        assert_eq!(ui.cur_w, 330.0);
    }

    #[test]
    fn nothing_is_left_half_way_while_hidden() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.bar_mode = true;
        ui.on_screen = false;
        ui.on_notification(NotifBanner::default());
        ui.tick(0.008);
        assert_eq!(ui.notif_chip_t, 1.0);
        ui.notif_until = Some(Instant::now());
        ui.tick(0.008);
        ui.tick(0.008);
        assert_eq!(ui.notif_chip_t, 0.0);
        // A lyric line that changed is simply there.
        let line = |time_secs: f64, text: &str| crate::lyrics::LyricLine { time_secs, text: text.to_string() };
        (ui.media.has_session, ui.media.is_playing) = (true, true);
        ui.media.title = "song".to_string();
        ui.lyrics.track_key = "song|".to_string();
        ui.lyrics.status = LyricStatus::Ready;
        ui.lyrics.lines = vec![line(1.0, "first"), line(5.0, "second")];
        for (secs, text) in [(2.0, "first"), (6.0, "second")] {
            ui.display_pos_secs = secs;
            ui.sync_active_lyric(Instant::now(), 0.008);
            assert_eq!((ui.lyric_cur_text.as_str(), ui.lyric_anim), (text, 1.0));
        }
    }

    /// An open media popup showing the lyrics of "a".
    fn popup_with_lyrics() -> UiState {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        (ui.media.has_session, ui.media.is_playing, ui.expanded) = (true, true, true);
        ui.media.title = "a".to_string();
        ui.lyrics = lyrics_of("a", LyricStatus::Ready);
        ui.tick(0.008);
        ui
    }

    fn lyrics_of(title: &str, status: LyricStatus) -> TrackLyrics {
        let line = crate::lyrics::LyricLine { time_secs: 0.0, text: format!("line of {title}") };
        TrackLyrics {
            track_key: format!("{title}|"),
            status,
            lines: if status == LyricStatus::Ready { vec![line] } else { Vec::new() },
            duration_secs: None,
        }
    }

    #[test]
    fn popup_keeps_the_lyric_room_while_the_next_songs_lyrics_are_looked_for() {
        let mut ui = popup_with_lyrics();
        let with_lyrics = ui.target_size();
        // The new song first, then the word that its lyrics are being looked for.
        ui.media.title = "b".to_string();
        ui.tick(0.008);
        assert_eq!(ui.target_size(), with_lyrics);
        assert!(ui.lyric_cur_text.ends_with('b'), "the new title, not a line of the old song");
        ui.lyrics = lyrics_of("b", LyricStatus::Loading);
        ui.tick(0.008);
        assert_eq!(ui.target_size(), with_lyrics);
        ui.lyrics = lyrics_of("b", LyricStatus::NotFound);
        ui.tick(0.008);
        assert!(ui.target_size().1 < with_lyrics.1, "none found: the room goes");
    }

    #[test]
    fn popup_buttons_stay_under_the_pointer_when_the_song_changes() {
        let mut ui = popup_with_lyrics();
        let with_lyrics = ui.target_size();
        ui.widgets.push(HitItem {
            rect: RectF { x: 0.0, y: 0.0, w: 30.0, h: 30.0 },
            action: WidgetAction::MediaNext,
        });
        (ui.mouse_x, ui.mouse_y) = (10.0, 10.0);
        ui.media.title = "b".to_string();
        ui.lyrics = lyrics_of("b", LyricStatus::NotFound);
        ui.tick(0.008);
        assert_eq!(ui.target_size(), with_lyrics, "pointer on Next");
        ui.mouse_x = 100.0;
        ui.tick(0.008);
        let without = ui.target_size();
        assert!(without.1 < with_lyrics.1, "pointer gone");
        // And back: a song that has lyrics waits for the pointer too.
        ui.mouse_x = 10.0;
        ui.media.title = "c".to_string();
        ui.lyrics = lyrics_of("c", LyricStatus::Ready);
        ui.tick(0.008);
        assert_eq!(ui.target_size(), without);
        ui.mouse_x = 100.0;
        ui.tick(0.008);
        assert_eq!(ui.target_size(), with_lyrics);
    }

    #[test]
    fn hidden_window_sleeps_on_a_deadline_only_a_drawn_frame_clears() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.volume_hud_until = Some(Instant::now());
        assert_eq!(ui.deadline_sleep_us(), Some(500));
        ui.on_screen = false;
        assert!(ui.deadline_sleep_us().is_some_and(|us| us >= 100_000));
    }

    #[test]
    fn window_change_repaints_only_the_bar_unless_a_popup_is_out() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let win = |t: &str| Some(crate::widgets::ActiveWindow { title: t.to_string(), app: String::new(), icon: None });
        (ui.dirty, ui.bar_dirty) = (false, false);
        ui.set_active_window(win("one"));
        assert!(!ui.dirty && ui.bar_dirty);
        ui.pop_open = true;
        ui.set_active_window(win("two"));
        assert!(ui.dirty);
    }

    #[test]
    fn focus_timer_uses_one_second_deadline_without_gpu_spin() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let (tw, th, tr) = ui.target_size();
        ui.cur_w = tw;
        ui.cur_h = th;
        ui.cur_r = tr;
        ui.cur_x = ui.target_x(tw);
        ui.focus_running = true;
        ui.focus_last_tick = Instant::now();
        assert!(
            !ui.is_animating(),
            "Pomodoro focus timer must NOT spin GPU frames between 1s ticks"
        );
        let dl = ui.next_deadline_us().expect("1s focus timer deadline");
        assert!(dl <= 1_050_000);
    }

    #[test]
    fn quick_second_media_update_keeps_undecoded_cover() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let mut first = MediaInfo {
            has_session: true,
            title: "Song B".to_string(),
            thumbnail_id: 5,
            ..MediaInfo::default()
        };
        first.thumbnail_bytes = Some(std::sync::Arc::new(vec![1u8; 16]));
        ui.on_media_update(first);
        // Same cover id, bytes already handed over, before any frame decoded them
        let second = MediaInfo {
            has_session: true,
            title: "Song B".to_string(),
            thumbnail_id: 5,
            position_secs: 1.0,
            ..MediaInfo::default()
        };
        ui.on_media_update(second);
        assert!(ui.media.thumbnail_bytes.is_some());
        // Once decoded (art_id caught up), later updates don't resurrect old bytes
        ui.art_id = 5;
        ui.media.thumbnail_bytes = None;
        ui.on_media_update(MediaInfo {
            has_session: true,
            title: "Song B".to_string(),
            thumbnail_id: 5,
            ..MediaInfo::default()
        });
        assert!(ui.media.thumbnail_bytes.is_none());
    }

    #[test]
    fn reminder_list_shows_every_day_and_scrolls() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let rm = |id, day, hour| crate::reminders::Reminder {
            id,
            text: "x".into(),
            year: 2030,
            month: 12,
            day,
            hour,
            minute: 0,
            fired: false,
            missed: false,
        };
        ui.reminders = vec![rm(1, 17, 9), rm(2, 17, 14), rm(3, 19, 9)];
        let kinds = |ui: &UiState| ui.rem_lines().0.iter().map(|l| (l.day.2, l.what)).collect::<Vec<_>>();
        use RemWhat::*;
        let all = vec![(17, Day), (17, Item(0)), (17, Item(1)), (19, Day), (19, Item(2))];
        assert_eq!(kinds(&ui), all);
        // A picked day with reminders is not added twice; one without gets its own line
        ui.cal_sel = Some((2030, 12, 19));
        assert_eq!(kinds(&ui), all);
        ui.cal_sel = Some((2030, 12, 18));
        assert_eq!(kinds(&ui)[3..5], [(18, Day), (18, Nothing)]);
        ui.cal_sel = Some((2030, 12, 25));
        assert_eq!(kinds(&ui)[5..], [(25, Day), (25, Nothing)]);
        let (lines, h) = ui.rem_lines();
        assert_eq!(h, lines.last().unwrap().y + REM_ROW_H);

        // The wheel glides over the list, stops at its ends and leaves the month alone
        ui.cal_t = 1.0;
        ui.cal_open = true;
        ui.cal_hover = true;
        ui.bar_mode = true;
        ui.rem_panel = Some(RectF { x: 0.0, y: 0.0, w: 250.0, h: 300.0 });
        ui.rem_scroll_max = 100.0;
        (ui.mouse_x, ui.mouse_y) = (50.0, 100.0);
        ui.on_wheel(-120);
        assert_eq!((ui.rem_scroll, ui.rem_scroll_to), (0.0, 60.0));
        assert!(ui.is_animating());
        ui.tick(0.01);
        assert!(ui.rem_scroll > 0.0 && ui.rem_scroll < 60.0);
        ui.on_wheel(-1200);
        for _ in 0..100 {
            ui.tick(0.01);
        }
        assert_eq!(ui.rem_scroll, 100.0);
        assert!(ui.cal_view.is_none());
        ui.dirty = false;
        ui.on_wheel(-120);
        assert!(!ui.dirty, "nothing to redraw at the end of the list");
    }

    #[test]
    fn an_open_settled_popup_is_not_repainted() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let area = RectF { x: 0.0, y: 0.0, w: 10.0, h: 10.0 };
        ui.bar_mode = true;
        ui.cal_open = true;
        ui.cal_t = ui.cal_target();
        ui.cal_tail = 3;
        ui.cal_rect = Some(area);
        assert!(!ui.popup_animating());
        ui.cal_rect = None;
        assert!(ui.popup_animating(), "what it leaves behind still gets cleared");
    }

    #[test]
    fn resting_on_another_pill_lets_go_of_the_popup_sooner() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.bar_pills[BarPop::Bluetooth.idx()] = Some(RectF { x: 100.0, y: 4.0, w: 40.0, h: 32.0 });
        assert_eq!(ui.aim_grace_ms(110.0, 20.0), AIM_GRACE_PILL_MS);
        assert_eq!(ui.aim_grace_ms(150.0, 20.0), AIM_GRACE_MS);
    }

    #[test]
    fn a_newer_version_is_told_until_the_user_says_no() {
        use crate::update::{Cmd, News};
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        let news = |version: &str, step: Step| News {
            offer: Some(Offer { version: version.into(), size: 1, step }),
            ..Default::default()
        };
        assert!(ui.update_offer().is_none());
        ui.on_update_news(news("2.0.0", Step::Waits));
        assert!(ui.update_offer().is_some());
        let mut effects = Vec::new();
        // Put off: this one, not the next.
        ui.update_click(UpdateAct::Later, &mut effects);
        ui.on_update_news(news("2.0.0", Step::Waits));
        assert!(ui.update_offer().is_none() && effects.is_empty());
        ui.on_update_news(news("2.0.1", Step::Waits));
        assert!(ui.update_offer().is_some());
        // Skipped: saved.
        ui.update_click(UpdateAct::Skip, &mut effects);
        assert!(ui.update_offer().is_none() && ui.config.skipped_version == "2.0.1");
        assert!(matches!(effects[..], [UiEffect::SaveConfig]));
        // Asked for in Settings: shown again.
        effects.clear();
        ui.update_click(UpdateAct::Check, &mut effects);
        assert!(ui.update_offer().is_some() && ui.config.skipped_version.is_empty());
        assert!(matches!(effects[..], [UiEffect::SaveConfig, UiEffect::Update(Cmd::Check)]));
        // The popup goes once it is being fetched.
        ui.open_bar_pop(BarPop::Update);
        ui.on_update_news(news("2.0.1", Step::Comes(3)));
        assert!(!ui.pop_open && ui.update_offer().is_some());
        // Its popup waits for a click, whatever the others do.
        assert!(ui.hover_opens("wifi") && !ui.hover_opens("update"));
    }

    #[test]
    fn audio_devices_open_as_their_button_was_left() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        for shown in [false, true] {
            let mut ui = UiState::new(AppConfig { show_audio_devices: shown, ..Default::default() }, hw.clone());
            ui.expanded = true;
            ui.tick(0.016);
            assert_eq!(ui.audio_picker_open, shown);
        }
    }

    #[test]
    fn island_scale_leaves_the_pill_in_the_bar_alone() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        ui.bar_mode = true;
        let size = ui.target_size();
        ui.config.scale = 1.25;
        assert_eq!(ui.target_size(), size);
        // A cursor pushed against the top of the screen is on it, and it says what it is for.
        assert_eq!(ui.hover_hit_rect().y, 0.0);
        assert!(!ui.media.has_session && ui.shows_media());
        ui.expanded = true;
        assert!(ui.target_size().0 > 504.0);
        ui.bar_mode = false;
        assert!(!ui.shows_media());
    }

    #[test]
    fn touchpad_swipe_flips_one_page_and_scales_volume() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig::default(), hw);
        // One swipe: many small deltas plus inertia -> exactly one step
        let steps: i32 = (0..40).map(|_| ui.wheel_step(-18)).sum();
        assert_eq!(steps, -1);
        // Fingers lifted for a moment -> the next swipe flips again
        ui.wheel_last = Some(Instant::now() - std::time::Duration::from_millis(400));
        let steps: i32 = (0..10).map(|_| ui.wheel_step(25)).sum();
        assert_eq!(steps, 1);
        // Mouse notches still step once per notch, even in quick succession
        assert_eq!(ui.wheel_step(-120), -1);
        assert_eq!(ui.wheel_step(-120), -1);
        // Volume: 4 points per notch, proportional for small deltas
        assert_eq!(ui.wheel_volume_points(120), 4);
        let pts: i32 = (0..6).map(|_| ui.wheel_volume_points(10)).sum();
        assert_eq!(pts, 2);
    }

    #[test]
    fn wheel_cycles_expanded_pages_and_controls_volume_when_collapsed() {
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(AppConfig { show_sys_stats: false, ..Default::default() }, hw);
        // Collapsed pill -> wheel adjusts volume
        let eff_collapsed = ui.on_wheel(120);
        assert!(matches!(
            eff_collapsed.first(),
            Some(UiEffect::AdjustVolume(4))
        ));

        // Expanded Island -> wheel down cycles Media -> Shelf -> Focus -> Media
        ui.expanded = true;
        assert_eq!(ui.expanded_panel, ExpandedPanel::Media);
        assert!(!ui.wants_live_sys_stats());
        assert!(ui.on_wheel(-120).is_empty());
        assert_eq!(ui.expanded_panel, ExpandedPanel::Shelf);
        assert!(ui.on_wheel(-120).is_empty());
        assert_eq!(ui.expanded_panel, ExpandedPanel::Focus);
        assert!(ui.on_wheel(-120).is_empty());
        assert_eq!(ui.expanded_panel, ExpandedPanel::Media);
        assert!(!ui.wants_live_sys_stats());
        // Wheel up cycles backwards
        assert!(ui.on_wheel(120).is_empty());
        assert_eq!(ui.expanded_panel, ExpandedPanel::Focus);
        // The device list being open (default) must not turn the wheel into volume
        ui.expanded_panel = ExpandedPanel::Media;
        ui.audio_picker_open = true;
        assert!(ui.on_wheel(-120).is_empty());
        assert_eq!(ui.expanded_panel, ExpandedPanel::Shelf);
    }

    #[test]
    fn per_song_lyric_offset_keys_by_youtube_video_id_and_adds_to_base() {
        let cfg = AppConfig {
            lyrics_offset_secs: 0.2,
            ..Default::default()
        };
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(cfg, hw);
        ui.media.title = "Nếu Những Tiếc Nuối".to_string();
        ui.media.artist = "Vũ.".to_string();
        ui.media.browser_tab_hint = Some(crate::notifications::BrowserTabHint {
            hwnd: 0,
            tab_index: Some(0),
            tab_title: "Nếu Những Tiếc Nuối - YouTube Music".to_string(),
            video_id: Some("e5Td3zrVdX4".to_string()),
        });
        assert_eq!(
            ui.active_song_offset_key().as_deref(),
            Some("yt:e5Td3zrVdX4")
        );
        ui.config
            .song_lyrics_offsets
            .insert("yt:e5Td3zrVdX4".to_string(), -12.0);
        assert!((ui.effective_lyrics_offset() - (-11.8)).abs() < 1e-4);

        // Switching to the Official Audio cut (different videoId) uses its own 0.0s per-song offset!
        ui.media.browser_tab_hint.as_mut().unwrap().video_id = Some("AAAAAAAAAAA".to_string());
        assert!((ui.effective_lyrics_offset() - 0.2).abs() < 1e-4);
    }

    #[test]
    fn file_drop_shelf_height_stays_above_render_threshold_and_auto_collapses_unhovered() {
        let cfg = AppConfig {
            scale: 0.85,
            ..Default::default()
        };
        let hw = HardwareProfile {
            detected_refresh_hz: 60,
            effective_fps_target: 60,
            effective_hit_test_hz: 60,
            cpu_cores: 4,
            total_ram_gb: 8.0,
            app_ram_mb: 10.0,
        };
        let mut ui = UiState::new(cfg, hw.clone());
        let fx = ui.on_files_dropped(vec!["C:\\tmp\\report.pdf".to_string()]);
        assert!(!fx.is_empty());
        assert!(ui.expanded);
        assert_eq!(ui.expanded_panel, ExpandedPanel::Shelf);
        assert!(ui.collapse_at.is_some()); // unhovered drop schedules graceful collapse
        let (_tw, th, _tr) = ui.target_size();
        assert!(th > 90.0 * 0.85 + 20.0);

        // Empty/whitespace drop does not trap the pill expanded
        let mut ui2 = UiState::new(AppConfig::default(), hw);
        assert!(ui2.on_files_dropped(vec!["   ".to_string()]).is_empty());
        assert!(!ui2.expanded);
    }

    fn glass_block(x: f32, w: f32, h: f32) -> Option<BarBlock> {
        Some(BarBlock { x, w, h, r: 14.0, soft: true, ..BarBlock::default() })
    }

    const STRIP: RectF = RectF { x: 0.0, y: 0.0, w: 1800.0, h: 34.0 };

    #[test]
    fn popup_growing_out_of_the_bar_repaints_only_itself() {
        let old = [glass_block(0.0, 300.0, 34.0), glass_block(800.0, 200.0, 100.0), glass_block(1400.0, 400.0, 34.0)];
        let mut new = old;
        new[1] = glass_block(700.0, 400.0, 250.0);
        let a = blocks_moved_area(&old, &new, STRIP).unwrap();
        assert!(a.x > 300.0 && a.x + a.w < 1400.0, "reaches the side blocks: {a:?}");
        assert!(a.x <= 700.0 - SOFT_FLARE && a.x + a.w >= 1100.0 + SOFT_FLARE, "cuts the curves: {a:?}");
        assert!(a.y <= 0.0 && a.y + a.h >= 250.0 + 20.0, "cuts the shadow: {a:?}");
    }

    #[test]
    fn a_closing_popup_repaints_the_place_it_leaves() {
        let old = [None, glass_block(700.0, 400.0, 250.0), None];
        let new = [None, glass_block(800.0, 200.0, 34.0), None];
        let a = blocks_moved_area(&old, &new, STRIP).unwrap();
        assert!(a.x <= 700.0 && a.x + a.w >= 1100.0 && a.y + a.h >= 250.0, "{a:?}");
    }

    #[test]
    fn a_side_block_that_moves_repaints_the_strip() {
        let old = [glass_block(0.0, 300.0, 34.0), glass_block(800.0, 200.0, 34.0), None];
        let mut new = old;
        new[0] = glass_block(0.0, 320.0, 34.0);
        let a = blocks_moved_area(&old, &new, STRIP).unwrap();
        assert!(a.x <= 0.0 && a.x + a.w >= 1800.0, "{a:?}");
        assert!(blocks_moved_area(&old, &old, STRIP).is_none());
    }

    #[test]
    fn middle_block_covers_the_popup_at_every_step() {
        let bar = BarBlock { x: 800.0, w: 200.0, h: 34.0, r: 14.0, soft: true, ..BarBlock::default() };
        let small = RectF { x: 820.0, y: 4.0, w: 160.0, h: 26.0 };
        assert_eq!(bar.grown_over(small, 13.0, 26.0), bar);
        let open = RectF { x: 700.0, y: 4.0, w: 400.0, h: 250.0 };
        let g = bar.grown_over(open, 28.0, 26.0);
        assert_eq!((g.x, g.y, g.w, g.h, g.r), (700.0, 0.0, 400.0, 254.0, 28.0));
    }

    #[test]
    fn block_blur_stays_inside_both_frames() {
        let a = BarBlock { x: 700.0, w: 400.0, h: 250.0, r: 20.0, soft: true, ..BarBlock::default() };
        let b = BarBlock { x: 690.0, w: 420.0, h: 230.0, r: 24.0, ..a };
        let i = a.inside_both(&b);
        assert_eq!((i.x, i.y, i.w, i.h, i.r), (700.0, 0.0, 400.0, 230.0, 24.0));
        assert_eq!(a.inside_both(&a), a);
    }
}
