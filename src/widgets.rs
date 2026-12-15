//! Top Bar widgets data: Recycle Bin, Wi-Fi, Bluetooth and the System Monitor popup.
//! (Plain data shared by every platform; the Windows reader lives in `widgets_win.rs`.)
//!
//! One background thread does all the reading so the UI thread never waits on a system call.
//! It stays light: cheap pill values (bin count, Wi-Fi link, connected Bluetooth devices) are
//! refreshed every 10-15 s, and the heavier reads (Wi-Fi network list, GPU / disk / network
//! counters, per-app usage) only run while the popup that shows them is open.

/// Which popup is open, so the worker knows what to keep fresh.
pub const WANT_NONE: u8 = 0;
pub const WANT_WIFI: u8 = 1;
pub const WANT_BT: u8 = 2;
pub const WANT_SYSMON: u8 = 3;
/// The keyboard language popup (read on the UI thread, nothing for the worker to do).
pub const WANT_KBD: u8 = 4;

/// One keyboard input language / layout the user has installed (Windows: an `HKL`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KbdLayout {
    pub id: isize,
    /// Short language code shown in the pill: "ENG", "VIE".
    pub abbr: String,
    /// "English (United States)"
    pub lang: String,
    /// Keyboard layout: "US", "Vietnamese".
    pub layout: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WifiNet {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
    pub connected: bool,
    /// Saved Windows profile for this network (empty = never joined).
    pub profile: String,
    /// `DOT11_AUTH_ALGORITHM` / `DOT11_CIPHER_ALGORITHM` the network advertises.
    pub auth: i32,
    pub cipher: i32,
    /// "Connect automatically" of the saved profile.
    pub auto_connect: Option<bool>,
}

impl WifiNet {
    /// Security this app can join with a typed password (or none); else Windows Settings.
    pub fn joinable(&self) -> bool {
        matches!(self.auth, 1 | 4 | 7 | 9 | 10)
    }
}

/// Wi-Fi actions from the popup (run on the widget thread).
#[derive(Clone, PartialEq)]
pub enum WifiCmd {
    /// Join a network: with its saved profile, or a new one (password for secured networks).
    Connect {
        ssid: String,
        profile: String,
        password: Option<String>,
        auth: i32,
        cipher: i32,
    },
    Disconnect,
    Forget(String),
    SetAutoConnect(String, bool),
}

impl std::fmt::Debug for WifiCmd {
    // Never print a typed password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WifiCmd::Connect { ssid, .. } => write!(f, "Connect({ssid})"),
            WifiCmd::Disconnect => write!(f, "Disconnect"),
            WifiCmd::Forget(p) => write!(f, "Forget({p})"),
            WifiCmd::SetAutoConnect(p, on) => write!(f, "SetAutoConnect({p}, {on})"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BtDevice {
    pub name: String,
    pub battery: Option<u8>,
    pub is_le: bool,
}

/// Top Bar: the window in front (its title and the app's icon).
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveWindow {
    pub title: String,
    /// The app's executable (icon cache key).
    pub app: String,
    pub icon: Option<std::sync::Arc<Vec<u8>>>,
}

/// Top Bar: one icon of the notification area (tray).
#[derive(Debug, Clone, PartialEq)]
pub struct TrayItem {
    pub key: u64,
    pub tip: String,
    pub icon: Option<std::sync::Arc<Vec<u8>>>,
    /// Changes whenever the app changes the icon image.
    pub icon_id: u64,
    /// The app's executable file name (`config.tray_hidden` matches it).
    pub exe: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppUsage {
    pub name: String,
    pub cpu: f32,
    pub mem_bytes: u64,
    pub pids: Vec<u32>,
    /// The app's icon (PNG), from its executable.
    pub icon: Option<std::sync::Arc<Vec<u8>>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SysMon {
    pub disk_active: Option<f32>,
    pub disk_bytes_s: f64,
    pub net_rx_s: f64,
    pub net_tx_s: f64,
    pub apps: Vec<AppUsage>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WidgetData {
    /// GPU 3D usage (%), for the GPU pill and the System Monitor.
    pub gpu: Option<f32>,
    pub bin_items: u64,
    pub bin_bytes: u64,
    pub has_wifi: bool,
    pub wifi_ssid: Option<String>,
    pub wifi_signal: u8,
    pub wifi_nets: Vec<WifiNet>,
    pub wifi_scanning: bool,
    /// Network being joined, and one that just failed to join.
    pub wifi_connecting: Option<String>,
    pub wifi_failed: Option<String>,
    pub bt_radio_on: Option<bool>,
    pub bt_devices: Vec<BtDevice>,
    /// The Bluetooth radio is being switched on / off (from the popup).
    pub bt_busy: bool,
    pub sysmon: SysMon,
}
