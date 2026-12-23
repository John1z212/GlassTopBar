//! Windows reader for the Top Bar widgets (see `widgets.rs` for the data it fills).

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::widgets::{
    AppUsage, BtDevice, SysMon, WidgetData, WifiCmd, WifiNet, WANT_BT, WANT_NONE, WANT_SYSMON,
    WANT_WIFI,
};

struct Shared {
    want: AtomicU8,
    active: AtomicBool,
    rescan: AtomicBool,
    /// The GPU pill is shown: keep its value fresh.
    gpu_pill: AtomicBool,
    /// Empty the Recycle Bin (asked for in its popup).
    empty_bin: AtomicBool,
    cmds: Mutex<Vec<WifiCmd>>,
    /// Bluetooth radio on / off asked for in the popup (the latest click wins).
    bt_set: Mutex<Option<bool>>,
    kick: (Mutex<bool>, Condvar),
}

pub struct WidgetsController {
    pub latest: Arc<Mutex<WidgetData>>,
    shared: Arc<Shared>,
}

impl WidgetsController {
    /// Tells the worker which popup is open (`WANT_*`); wakes it at once when that changes.
    pub fn set_want(&self, want: u8) {
        if self.shared.want.swap(want, Ordering::Relaxed) != want {
            self.kick();
        }
    }

    /// The Top Bar is shown: keep the pill values fresh. Off = the worker sleeps.
    pub fn set_active(&self, on: bool) {
        if self.shared.active.swap(on, Ordering::Relaxed) != on && on {
            self.kick();
        }
    }

    pub fn set_gpu_pill(&self, on: bool) {
        if self.shared.gpu_pill.swap(on, Ordering::Relaxed) != on && on {
            self.kick();
        }
    }

    /// Connect / disconnect / forget / auto-connect, run on the widget thread.
    pub fn wifi_cmd(&self, cmd: WifiCmd) {
        if let Ok(mut q) = self.shared.cmds.lock() {
            q.push(cmd);
        }
        self.kick();
    }

    /// Turns the Bluetooth radio on or off, on the widget thread.
    pub fn set_bluetooth(&self, on: bool) {
        if let Ok(mut s) = self.shared.bt_set.lock() {
            *s = Some(on);
        }
        self.kick();
    }

    pub fn rescan_wifi(&self) {
        self.shared.rescan.store(true, Ordering::Relaxed);
        if let Ok(mut d) = self.latest.lock() {
            d.wifi_scanning = true;
        }
        self.kick();
    }

    /// Empties the Recycle Bin on the widget thread, then re-reads it.
    pub fn empty_recycle_bin(&self) {
        self.shared.empty_bin.store(true, Ordering::Relaxed);
        self.kick();
    }

    /// Re-reads everything soon (e.g. after an app was ended).
    pub fn refresh(&self) {
        self.kick();
    }

    fn kick(&self) {
        let (m, cv) = &self.shared.kick;
        if let Ok(mut k) = m.lock() {
            *k = true;
            cv.notify_one();
        }
    }
}

pub fn start(hwnd_raw: isize, msg_id: u32) -> WidgetsController {
    let latest = Arc::new(Mutex::new(WidgetData::default()));
    let shared = Arc::new(Shared {
        want: AtomicU8::new(WANT_NONE),
        active: AtomicBool::new(false),
        rescan: AtomicBool::new(false),
        gpu_pill: AtomicBool::new(false),
        empty_bin: AtomicBool::new(false),
        cmds: Mutex::new(Vec::new()),
        bt_set: Mutex::new(None),
        kick: (Mutex::new(false), Condvar::new()),
    });
    let latest_ref = latest.clone();
    let sh = shared.clone();
    let _ = std::thread::Builder::new()
        .name("bar-widgets".to_string())
        .stack_size(512 * 1024)
        .spawn(move || worker(hwnd_raw, msg_id, latest_ref, sh));
    WidgetsController { latest, shared }
}

fn worker(hwnd_raw: isize, msg_id: u32, latest: Arc<Mutex<WidgetData>>, sh: Arc<Shared>) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let mut wlan = Wlan::open();
    let mut counters: Option<SysCounters> = None;
    let mut gpu: Option<GpuCounter> = None;
    let mut last_gpu: Option<Instant> = None;
    let mut procs = ProcSampler::default();
    let mut icons: std::collections::HashMap<String, Option<Arc<Vec<u8>>>> =
        std::collections::HashMap::new();
    // Network being joined: (ssid, profile created for it, started)
    let mut joining: Option<(String, Option<String>, Instant)> = None;
    let mut failed_at: Option<Instant> = None;
    let mut last_cheap: Option<Instant> = None;
    let mut last_bt: Option<Instant> = None;
    // Switching the Bluetooth radio: re-read it often until then.
    let mut bt_busy_until: Option<Instant> = None;
    let mut scan_started: Option<Instant> = None;
    let mut prev_want = WANT_NONE;

    loop {
        let active = sh.active.load(Ordering::Relaxed);
        let want = sh.want.load(Ordering::Relaxed);
        let now = Instant::now();
        let mut next = if let Ok(d) = latest.lock() {
            d.clone()
        } else {
            WidgetData::default()
        };

        // Wi-Fi actions from the popup
        let cmds: Vec<WifiCmd> = sh.cmds.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        if !cmds.is_empty() {
            if wlan.is_none() {
                wlan = Wlan::open();
            }
            if let Some(w) = wlan.as_ref() {
                for c in cmds {
                    match c {
                        WifiCmd::Connect { ssid, profile, password, auth, cipher } => {
                            let (prof, created) = if profile.is_empty() {
                                match w.add_profile(&ssid, password.as_deref(), auth, cipher) {
                                    Some(p) => (p, true),
                                    None => {
                                        next.wifi_failed = Some(ssid);
                                        failed_at = Some(now);
                                        continue;
                                    }
                                }
                            } else {
                                (profile, false)
                            };
                            if w.connect(&prof) {
                                next.wifi_connecting = Some(ssid.clone());
                                next.wifi_failed = None;
                                joining = Some((ssid, created.then_some(prof), now));
                            } else {
                                if created {
                                    w.delete_profile(&prof);
                                }
                                next.wifi_failed = Some(ssid);
                                failed_at = Some(now);
                            }
                        }
                        WifiCmd::Disconnect => w.disconnect(),
                        WifiCmd::Forget(p) => w.delete_profile(&p),
                        WifiCmd::SetAutoConnect(p, on) => w.set_auto_connect(&p, on),
                    }
                }
                next.wifi_nets = w.networks(true);
                let (ssid, sig) = current_of(&next.wifi_nets);
                next.wifi_ssid = ssid;
                next.wifi_signal = sig;
            }
        }
        if let Some((ssid, created, at)) = joining.clone() {
            let cur = wlan.as_ref().and_then(|w| w.current().0);
            if cur.as_deref() == Some(ssid.as_str()) {
                joining = None;
                next.wifi_connecting = None;
            } else if now.duration_since(at) > Duration::from_secs(15) {
                // Wrong password / out of range: drop the profile we made, like Windows does.
                if let (Some(p), Some(w)) = (created, wlan.as_ref()) {
                    w.delete_profile(&p);
                }
                joining = None;
                next.wifi_connecting = None;
                next.wifi_failed = Some(ssid);
                failed_at = Some(now);
            }
        }
        if failed_at.is_some_and(|t| now.duration_since(t) > Duration::from_secs(5)) {
            failed_at = None;
            next.wifi_failed = None;
        }

        // GPU usage for the GPU pill (every 2 s) and the System Monitor (every 1 s)
        let gpu_on = active && (sh.gpu_pill.load(Ordering::Relaxed) || want == WANT_SYSMON);
        if gpu_on {
            let every = if want == WANT_SYSMON { 950 } else { 1950 };
            if last_gpu.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(every)) {
                let g = gpu.get_or_insert_with(GpuCounter::open);
                if let Some(v) = g.sample() {
                    next.gpu = Some(v);
                }
                last_gpu = Some(now);
            }
        } else if gpu.is_some() {
            gpu = None;
            last_gpu = None;
            // Hidden: the last reading stays until there is a new one.
            if active {
                next.gpu = None;
            }
        }

        let emptied = sh.empty_bin.swap(false, Ordering::Relaxed);
        if emptied {
            empty_recycle_bin();
        }
        if active {
            if last_cheap.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(10))
                || want != prev_want
                || emptied
            {
                let (items, bytes) = recycle_bin();
                next.bin_items = items;
                next.bin_bytes = bytes;
                if let Some(w) = wlan.as_ref() {
                    next.has_wifi = true;
                    let (ssid, sig) = w.current();
                    next.wifi_ssid = ssid;
                    next.wifi_signal = sig;
                } else {
                    next.has_wifi = false;
                }
                last_cheap = Some(now);
            }
            if let Some(on) = sh.bt_set.lock().ok().and_then(|mut s| s.take()) {
                bt_set_radio(on);
                bt_busy_until = Some(now + Duration::from_secs(6));
                next.bt_busy = true;
                last_bt = None;
            }
            if bt_busy_until.is_some_and(|t| now >= t) {
                bt_busy_until = None;
                next.bt_busy = false;
            }
            let bt_every = match want {
                _ if bt_busy_until.is_some() => 600,
                WANT_BT => 3000,
                _ => 15000,
            };
            if last_bt.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(bt_every))
                || (want == WANT_BT && prev_want != WANT_BT)
            {
                next.bt_radio_on = bt_radio_on();
                next.bt_devices = if next.bt_radio_on == Some(false) {
                    Vec::new()
                } else {
                    bt_connected_devices()
                };
                last_bt = Some(now);
            }
        }

        if want == WANT_WIFI {
            if wlan.is_none() {
                wlan = Wlan::open();
            }
            if let Some(w) = wlan.as_ref() {
                // Opening the popup scans too (Windows' cached list may be minutes old).
                if sh.rescan.swap(false, Ordering::Relaxed) || prev_want != WANT_WIFI {
                    w.scan();
                    scan_started = Some(now);
                }
                next.wifi_nets = w.networks(true);
                let (ssid, sig) = current_of(&next.wifi_nets);
                next.wifi_ssid = ssid;
                next.wifi_signal = sig;
            }
            // A scan reports back within ~4 s; keep the spinner until then.
            next.wifi_scanning =
                scan_started.is_some_and(|t| now.duration_since(t) < Duration::from_millis(4000));
        } else {
            sh.rescan.store(false, Ordering::Relaxed);
            next.wifi_scanning = false;
            scan_started = None;
        }

        if want == WANT_SYSMON {
            let c = counters.get_or_insert_with(SysCounters::open);
            c.sample(&mut next.sysmon);
            let mut apps = procs.sample(16);
            if icons.len() > 160 {
                icons.clear();
            }
            for a in &mut apps {
                let key = a.name.to_lowercase();
                let icon = icons
                    .entry(key)
                    .or_insert_with(|| {
                        a.pids
                            .iter()
                            .find_map(|&pid| process_path(pid))
                            .and_then(|p| crate::notifications::file_icon_png(&p, 48))
                    })
                    .clone();
                a.icon = icon;
            }
            next.sysmon.apps = apps;
        } else if prev_want == WANT_SYSMON {
            // Popup closed: drop the counters (they hold PDH buffers) and old samples.
            counters = None;
            procs = ProcSampler::default();
            next.sysmon = SysMon::default();
        }
        prev_want = want;

        let changed = latest.lock().map(|mut d| {
            let changed = *d != next;
            if changed {
                *d = next;
            }
            changed
        });
        if changed.unwrap_or(false) {
            unsafe {
                let _ = PostMessageW(
                    windows::Win32::Foundation::HWND(hwnd_raw as *mut _),
                    msg_id,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }

        let wait = match want {
            _ if joining.is_some() || failed_at.is_some() => Duration::from_millis(700),
            _ if bt_busy_until.is_some() => Duration::from_millis(600),
            WANT_SYSMON => Duration::from_millis(1000),
            WANT_WIFI if scan_started.is_some() => Duration::from_millis(700),
            WANT_WIFI | WANT_BT => Duration::from_millis(3000),
            _ if active => Duration::from_secs(10),
            _ => Duration::from_secs(3600),
        };
        let wait = if gpu_on { wait.min(Duration::from_millis(2000)) } else { wait };
        let (m, cv) = &sh.kick;
        if let Ok(mut k) = m.lock() {
            if !*k {
                k = cv.wait_timeout(k, wait).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
            }
            *k = false;
        }
    }
}

// ---------------------------------------------------------------- Recycle Bin

fn recycle_bin() -> (u64, u64) {
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // Null root = every drive's bin.
    if unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.is_ok() {
        (info.i64NumItems.max(0) as u64, info.i64Size.max(0) as u64)
    } else {
        (0, 0)
    }
}

/// Empties every drive's Recycle Bin (the popup already asked to confirm).
fn empty_recycle_bin() {
    use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI};
    unsafe {
        let _ = SHEmptyRecycleBinW(windows::Win32::Foundation::HWND::default(), PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI);
    }
}

/// Opens the Recycle Bin folder in Explorer.
pub fn open_recycle_bin() {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from("open"),
            &HSTRING::from("explorer.exe"),
            &HSTRING::from("shell:RecycleBinFolder"),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Opens a Windows Settings page (`ms-settings:...`).
pub fn open_settings(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(
            None,
            &HSTRING::from("open"),
            &HSTRING::from(uri),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

// ---------------------------------------------------------------- Wi-Fi

struct Wlan {
    handle: HANDLE,
    iface: GUID,
}

impl Wlan {
    fn open() -> Option<Self> {
        use windows::Win32::NetworkManagement::WiFi::{
            WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle,
            WLAN_INTERFACE_INFO_LIST,
        };
        unsafe {
            let mut ver = 0u32;
            let mut handle = HANDLE::default();
            if WlanOpenHandle(2, None, &mut ver, &mut handle) != 0 {
                return None;
            }
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
                let _ = WlanCloseHandle(handle, None);
                return None;
            }
            let n = (*list).dwNumberOfItems as usize;
            let first = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), n).first().map(|i| i.InterfaceGuid);
            WlanFreeMemory(list as *const _);
            match first {
                Some(iface) => Some(Self { handle, iface }),
                None => {
                    let _ = WlanCloseHandle(handle, None);
                    None
                }
            }
        }
    }

    fn scan(&self) {
        use windows::Win32::NetworkManagement::WiFi::WlanScan;
        unsafe {
            let _ = WlanScan(self.handle, &self.iface, None, None, None);
        }
    }

    /// Visible networks, one entry per name: connected first, then by signal.
    /// `with_auto` also reads each saved profile's "connect automatically".
    fn networks(&self, with_auto: bool) -> Vec<WifiNet> {
        use windows::Win32::NetworkManagement::WiFi::{
            WlanFreeMemory, WlanGetAvailableNetworkList, WLAN_AVAILABLE_NETWORK_CONNECTED,
            WLAN_AVAILABLE_NETWORK_LIST,
        };
        let mut out: Vec<WifiNet> = Vec::new();
        unsafe {
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            if WlanGetAvailableNetworkList(self.handle, &self.iface, 0, None, &mut list) != 0
                || list.is_null()
            {
                return out;
            }
            let n = (*list).dwNumberOfItems as usize;
            for net in std::slice::from_raw_parts((*list).Network.as_ptr(), n) {
                let len = (net.dot11Ssid.uSSIDLength as usize).min(32);
                let ssid = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..len]).trim().to_string();
                if ssid.is_empty() {
                    continue;
                }
                let pn = &net.strProfileName;
                let plen = pn.iter().position(|&c| c == 0).unwrap_or(pn.len());
                let entry = WifiNet {
                    ssid,
                    signal: net.wlanSignalQuality.min(100) as u8,
                    secured: net.bSecurityEnabled.as_bool(),
                    connected: net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    profile: String::from_utf16_lossy(&pn[..plen]),
                    auth: net.dot11DefaultAuthAlgorithm.0,
                    cipher: net.dot11DefaultCipherAlgorithm.0,
                    auto_connect: None,
                };
                match out.iter_mut().find(|e| e.ssid == entry.ssid) {
                    Some(e) => {
                        e.signal = e.signal.max(entry.signal);
                        e.connected |= entry.connected;
                        e.secured |= entry.secured;
                        if e.profile.is_empty() {
                            e.profile = entry.profile;
                        }
                    }
                    None => out.push(entry),
                }
            }
            WlanFreeMemory(list as *const _);
        }
        out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
        out.truncate(12);
        if with_auto {
            for n in out.iter_mut().filter(|n| !n.profile.is_empty()) {
                n.auto_connect = self
                    .profile_xml(&n.profile)
                    .map(|x| x.contains("<connectionMode>auto</connectionMode>"));
            }
        }
        out
    }

    fn current(&self) -> (Option<String>, u8) {
        current_of(&self.networks(false))
    }

    fn profile_xml(&self, name: &str) -> Option<String> {
        use windows::core::PWSTR;
        use windows::Win32::NetworkManagement::WiFi::{WlanFreeMemory, WlanGetProfile};
        unsafe {
            let mut xml = PWSTR::null();
            let mut flags = 0u32;
            if WlanGetProfile(self.handle, &self.iface, &HSTRING::from(name), None, &mut xml, Some(&mut flags), None) != 0
                || xml.is_null()
            {
                return None;
            }
            let out = xml.to_string().ok();
            WlanFreeMemory(xml.0 as *const _);
            out
        }
    }

    fn set_profile(&self, xml: &str) -> bool {
        use windows::Win32::NetworkManagement::WiFi::WlanSetProfile;
        let mut reason = 0u32;
        unsafe {
            WlanSetProfile(self.handle, &self.iface, 0, &HSTRING::from(xml), PCWSTR::null(), true, None, &mut reason) == 0
        }
    }

    fn set_auto_connect(&self, name: &str, on: bool) {
        let Some(xml) = self.profile_xml(name) else {
            return;
        };
        let (from, to) = if on {
            ("<connectionMode>manual</connectionMode>", "<connectionMode>auto</connectionMode>")
        } else {
            ("<connectionMode>auto</connectionMode>", "<connectionMode>manual</connectionMode>")
        };
        if xml.contains(from) {
            self.set_profile(&xml.replacen(from, to, 1));
        }
    }

    /// Saves a new profile for `ssid` (open, or WPA/WPA2/WPA3 personal with `password`).
    fn add_profile(&self, ssid: &str, password: Option<&str>, auth: i32, cipher: i32) -> Option<String> {
        let xml = profile_xml_for(ssid, password, auth, cipher)?;
        self.set_profile(&xml).then(|| ssid.to_string())
    }

    fn connect(&self, profile: &str) -> bool {
        use windows::Win32::NetworkManagement::WiFi::{
            dot11_BSS_type_infrastructure, wlan_connection_mode_profile, WlanConnect,
            WLAN_CONNECTION_PARAMETERS,
        };
        let name = HSTRING::from(profile);
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(name.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        unsafe { WlanConnect(self.handle, &self.iface, &params, None) == 0 }
    }

    fn disconnect(&self) {
        unsafe {
            let _ = windows::Win32::NetworkManagement::WiFi::WlanDisconnect(self.handle, &self.iface, None);
        }
    }

    fn delete_profile(&self, name: &str) {
        unsafe {
            let _ = windows::Win32::NetworkManagement::WiFi::WlanDeleteProfile(
                self.handle,
                &self.iface,
                &HSTRING::from(name),
                None,
            );
        }
    }
}

fn current_of(nets: &[WifiNet]) -> (Option<String>, u8) {
    nets.iter()
        .find(|n| n.connected)
        .map_or((None, 0), |n| (Some(n.ssid.clone()), n.signal))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// WLAN profile XML for joining a personal network (what Windows saves when you join one).
fn profile_xml_for(ssid: &str, password: Option<&str>, auth: i32, cipher: i32) -> Option<String> {
    let auth_s = match auth {
        1 => "open",
        4 => "WPAPSK",
        7 => "WPA2PSK",
        9 => "WPA3SAE",
        10 => "OWE",
        _ => return None,
    };
    let enc = match (auth, cipher) {
        (1, _) => "none",
        (_, 2) => "TKIP",
        _ => "AES",
    };
    let key = match (auth, password) {
        (1 | 10, _) => String::new(),
        (_, Some(pw)) if (8..=63).contains(&pw.chars().count()) => format!(
            "<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            xml_escape(pw)
        ),
        _ => return None,
    };
    let hex: String = ssid.bytes().map(|b| format!("{b:02X}")).collect();
    let name = xml_escape(ssid);
    Some(format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{auth_s}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"
    ))
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::NetworkManagement::WiFi::WlanCloseHandle(self.handle, None);
        }
    }
}

// ---------------------------------------------------------------- Bluetooth

fn bt_radio_on() -> Option<bool> {
    use windows::Devices::Radios::{Radio, RadioKind, RadioState};
    let radios = Radio::GetRadiosAsync().ok()?.get().ok()?;
    let mut found = None;
    for r in radios {
        if r.Kind().ok() == Some(RadioKind::Bluetooth) {
            let on = r.State().ok() == Some(RadioState::On);
            found = Some(found.unwrap_or(false) || on);
        }
    }
    found
}

/// Same as the switch in Windows' Bluetooth settings.
fn bt_set_radio(on: bool) {
    use windows::Devices::Radios::{Radio, RadioKind, RadioState};
    let _ = Radio::RequestAccessAsync().and_then(|op| op.get());
    let Ok(radios) = Radio::GetRadiosAsync().and_then(|op| op.get()) else {
        return;
    };
    let state = if on { RadioState::On } else { RadioState::Off };
    for r in radios {
        if r.Kind().ok() == Some(RadioKind::Bluetooth) {
            let _ = r.SetStateAsync(state).and_then(|op| op.get());
        }
    }
}

/// Remote address (12 upper-case hex digits) at the end of a Bluetooth endpoint id such as
/// `Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:01`.
fn bt_address_from_id(id: &str) -> Option<String> {
    let tail = id.rsplit('-').next()?;
    let hex: String = tail.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (hex.len() == 12).then(|| hex.to_ascii_uppercase())
}

fn bt_connected_devices() -> Vec<BtDevice> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
    use windows::Devices::Enumeration::DeviceInformation;
    let batteries = bt_battery_by_address();
    let mut out: Vec<BtDevice> = Vec::new();
    let selectors = [
        (BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected), false),
        (BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected), true),
    ];
    for (sel, is_le) in selectors {
        let Ok(sel) = sel else { continue };
        let Ok(found) = DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|op| op.get()) else {
            continue;
        };
        for d in found {
            let name = d.Name().map(|n| n.to_string()).unwrap_or_default();
            let name = name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            let addr = d.Id().ok().and_then(|id| bt_address_from_id(&id.to_string()));
            let battery = addr.and_then(|a| batteries.iter().find(|(k, _)| *k == a).map(|(_, v)| *v));
            // A dual-mode device (e.g. earbuds) shows up once per radio: keep one entry.
            match out.iter_mut().find(|e| e.name == name) {
                Some(e) => e.battery = e.battery.or(battery),
                None => out.push(BtDevice { name, battery, is_le }),
            }
        }
    }
    out
}

/// Battery level Windows reads from hands-free / LE devices (`DEVPKEY_Bluetooth_Battery`),
/// keyed by the remote address found in each Bluetooth device node's id.
fn bt_battery_by_address() -> Vec<(String, u8)> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW,
        CM_Locate_DevNodeW, CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT,
        CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{DEVPROPKEY, DEVPROPTYPE};
    const BATTERY: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
        pid: 2,
    };
    let mut out = Vec::new();
    for enumerator in ["BTHENUM", "BTHLE", "BTHLEDEVICE"] {
        let filter = HSTRING::from(enumerator);
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
        unsafe {
            let mut len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut len, &filter, flags) != CR_SUCCESS || len < 2 {
                continue;
            }
            let mut buf = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(&filter, &mut buf, flags) != CR_SUCCESS {
                continue;
            }
            for raw in buf.split(|&c| c == 0).filter(|s| !s.is_empty()) {
                let id = String::from_utf16_lossy(raw);
                let mut wide: Vec<u16> = raw.to_vec();
                wide.push(0);
                let mut inst = 0u32;
                if CM_Locate_DevNodeW(&mut inst, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
                    != CR_SUCCESS
                {
                    continue;
                }
                let mut ty = DEVPROPTYPE::default();
                let mut val = 0u8;
                let mut size = 1u32;
                if CM_Get_DevNode_PropertyW(inst, &BATTERY, &mut ty, Some(&mut val), &mut size, 0)
                    != CR_SUCCESS
                    || size != 1
                {
                    continue;
                }
                if let Some(addr) = devnode_address(&id) {
                    if !out.iter().any(|(a, _): &(String, u8)| *a == addr) {
                        out.push((addr, val.min(100)));
                    }
                }
            }
        }
    }
    out
}

/// The remote address inside a Bluetooth device-node id: the last run of exactly 12 hex digits
/// (`..._001122334455_C00000000`, `BTHLE\DEV_AABBCCDDEE02\...`).
fn devnode_address(id: &str) -> Option<String> {
    id.rsplit(|c: char| !c.is_ascii_alphanumeric())
        .find(|p| p.len() == 12 && p.chars().all(|c| c.is_ascii_hexdigit()) && *p != "000000000000")
        .map(|p| p.to_ascii_uppercase())
}

// ---------------------------------------------------------------- System Monitor

struct SysCounters {
    query: isize,
    disk_idle: isize,
    disk_bytes: isize,
    net_rx: isize,
    net_tx: isize,
    primed: bool,
}

impl SysCounters {
    fn open() -> Self {
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhOpenQueryW};
        let mut s = Self {
            query: 0,
            disk_idle: 0,
            disk_bytes: 0,
            net_rx: 0,
            net_tx: 0,
            primed: false,
        };
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut s.query) != 0 {
                s.query = 0;
                return s;
            }
            let add = |path: &str, out: &mut isize| {
                if PdhAddEnglishCounterW(s.query, &HSTRING::from(path), 0, out) != 0 {
                    *out = 0;
                }
            };
            add("\\PhysicalDisk(_Total)\\% Idle Time", &mut s.disk_idle);
            add("\\PhysicalDisk(_Total)\\Disk Bytes/sec", &mut s.disk_bytes);
            add("\\Network Interface(*)\\Bytes Received/sec", &mut s.net_rx);
            add("\\Network Interface(*)\\Bytes Sent/sec", &mut s.net_tx);
        }
        s
    }

    fn sample(&mut self, out: &mut SysMon) {
        use windows::Win32::System::Performance::PdhCollectQueryData;
        if self.query == 0 {
            return;
        }
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return;
        }
        // Rate counters need two samples.
        if !self.primed {
            self.primed = true;
            return;
        }
        out.disk_active = sum_counter(self.disk_idle).map(|v| (100.0 - v).clamp(0.0, 100.0) as f32);
        out.disk_bytes_s = sum_counter(self.disk_bytes).unwrap_or(0.0);
        out.net_rx_s = sum_counter(self.net_rx).unwrap_or(0.0);
        out.net_tx_s = sum_counter(self.net_tx).unwrap_or(0.0);
    }
}

impl Drop for SysCounters {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = windows::Win32::System::Performance::PdhCloseQuery(self.query);
            }
        }
    }
}

/// GPU 3D-engine usage (what Task Manager shows as "3D"), its own small PDH query so the GPU
/// pill doesn't pay for the System Monitor's disk / network counters.
struct GpuCounter {
    query: isize,
    counter: isize,
    primed: bool,
}

impl GpuCounter {
    fn open() -> Self {
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhOpenQueryW};
        let mut s = Self { query: 0, counter: 0, primed: false };
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut s.query) != 0 {
                s.query = 0;
                return s;
            }
            if PdhAddEnglishCounterW(
                s.query,
                &HSTRING::from("\\GPU Engine(*engtype_3D)\\Utilization Percentage"),
                0,
                &mut s.counter,
            ) != 0
            {
                s.counter = 0;
            }
        }
        s
    }

    fn sample(&mut self) -> Option<f32> {
        use windows::Win32::System::Performance::PdhCollectQueryData;
        if self.query == 0 || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        if !self.primed {
            self.primed = true;
            return None;
        }
        sum_counter(self.counter).map(|v| v.clamp(0.0, 100.0) as f32)
    }
}

impl Drop for GpuCounter {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = windows::Win32::System::Performance::PdhCloseQuery(self.query);
            }
        }
    }
}

/// Sum of every instance of a (wildcard) counter.
fn sum_counter(counter: isize) -> Option<f64> {
    use windows::Win32::System::Performance::{
        PdhGetFormattedCounterArrayW, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_MORE_DATA,
    };
    if counter == 0 {
        return None;
    }
    // PDH_FMT_DOUBLE | PDH_FMT_NOCAP100
    let fmt = PDH_FMT(0x0000_0200 | 0x0000_8000);
    unsafe {
        let mut size = 0u32;
        let mut count = 0u32;
        let r = PdhGetFormattedCounterArrayW(counter, fmt, &mut size, &mut count, None);
        if r != PDH_MORE_DATA || size == 0 {
            return if r == 0 { Some(0.0) } else { None };
        }
        let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = Vec::with_capacity((size as usize).div_ceil(item));
        let ptr = buf.as_mut_ptr();
        if PdhGetFormattedCounterArrayW(counter, fmt, &mut size, &mut count, Some(ptr)) != 0 {
            return None;
        }
        let items = std::slice::from_raw_parts(ptr, count as usize);
        Some(
            items
                .iter()
                .filter(|i| i.FmtValue.CStatus == 0 || i.FmtValue.CStatus == 1)
                .map(|i| i.FmtValue.Anonymous.doubleValue)
                .sum(),
        )
    }
}

/// Per-app CPU and memory from one `NtQuerySystemInformation` snapshot (what Task Manager
/// reads), grouped by executable name.
#[derive(Default)]
struct ProcSampler {
    prev: Vec<(u32, u64)>,
    prev_at: Option<Instant>,
}

impl ProcSampler {
    fn sample(&mut self, top: usize) -> Vec<AppUsage> {
        use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
        use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;
        let mut buf: Vec<u64> = vec![0; 256 * 1024];
        let mut needed = 0u32;
        let ok = unsafe {
            loop {
                let st = NtQuerySystemInformation(
                    SystemProcessInformation,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 8) as u32,
                    &mut needed,
                );
                if st.is_ok() {
                    break true;
                }
                // STATUS_INFO_LENGTH_MISMATCH
                if st.0 as u32 == 0xC000_0004 && buf.len() < 8 * 1024 * 1024 {
                    buf.resize((needed as usize / 8 + 16 * 1024).max(buf.len() * 2), 0);
                    continue;
                }
                break false;
            }
        };
        if !ok {
            return Vec::new();
        }
        let now = Instant::now();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
        let elapsed_100ns = self
            .prev_at
            .map(|t| now.duration_since(t).as_secs_f64() * 1e7)
            .unwrap_or(0.0);
        let own_pid = std::process::id();
        let mut cur: Vec<(u32, u64)> = Vec::with_capacity(400);
        let mut apps: Vec<AppUsage> = Vec::new();
        unsafe {
            let base = buf.as_ptr() as *const u8;
            let mut off = 0usize;
            loop {
                let p = &*(base.add(off) as *const SYSTEM_PROCESS_INFORMATION);
                let pid = p.UniqueProcessId.0 as usize as u32;
                let r = &p.Reserved1;
                let rd = |o: usize| i64::from_le_bytes(r[o..o + 8].try_into().unwrap_or([0; 8]));
                let private_ws = rd(0).max(0) as u64;
                let cpu_time = (rd(32).max(0) + rd(40).max(0)) as u64;
                cur.push((pid, cpu_time));
                if pid != 0 && pid != 4 && pid != own_pid && !p.ImageName.Buffer.is_null() {
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                        p.ImageName.Buffer.0,
                        (p.ImageName.Length / 2) as usize,
                    ));
                    let cpu = match self.prev.binary_search_by_key(&pid, |e| e.0) {
                        Ok(i) if elapsed_100ns > 0.0 => {
                            (cpu_time.saturating_sub(self.prev[i].1) as f64 / elapsed_100ns / cores
                                * 100.0) as f32
                        }
                        _ => 0.0,
                    };
                    let key = name.strip_suffix(".exe").unwrap_or(&name).to_string();
                    if !is_system_process(&key) {
                        match apps.iter_mut().find(|a| a.name.eq_ignore_ascii_case(&key)) {
                            Some(a) => {
                                a.cpu += cpu;
                                a.mem_bytes += private_ws;
                                a.pids.push(pid);
                            }
                            None => apps.push(AppUsage {
                                name: key,
                                cpu,
                                mem_bytes: private_ws,
                                pids: vec![pid],
                                icon: None,
                            }),
                        }
                    }
                }
                if p.NextEntryOffset == 0 {
                    break;
                }
                off += p.NextEntryOffset as usize;
            }
        }
        cur.sort_unstable_by_key(|e| e.0);
        self.prev = cur;
        self.prev_at = Some(now);
        // Busiest first; ties (first sample) by memory.
        apps.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.mem_bytes.cmp(&a.mem_bytes))
        });
        apps.truncate(top);
        for a in &mut apps {
            a.cpu = a.cpu.clamp(0.0, 100.0);
        }
        apps
    }
}

/// Full path of a process's executable.
fn process_path(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Core Windows processes that must not be offered for "End task".
fn is_system_process(name: &str) -> bool {
    const SYS: [&str; 16] = [
        "System", "Registry", "smss", "csrss", "wininit", "winlogon", "services", "lsass",
        "svchost", "fontdrvhost", "dwm", "Memory Compression", "Secure System", "LsaIso",
        "MsMpEng", "explorer",
    ];
    SYS.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Ends every process of an app (like Task Manager's "End task" on an app group).
pub fn end_app(pids: &[u32]) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    for &pid in pids {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_addresses_match_between_endpoint_and_devnode_ids() {
        assert_eq!(
            bt_address_from_id("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:01").as_deref(),
            Some("AABBCCDDEE01")
        );
        assert_eq!(
            devnode_address(
                "BTHENUM\\{0000111E-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\\7&1234567&0&001122334455_C00000000"
            )
            .as_deref(),
            Some("001122334455")
        );
        assert_eq!(
            devnode_address("BTHLE\\DEV_AABBCCDDEE02\\7&12345678&0&AABBCCDDEE02").as_deref(),
            Some("AABBCCDDEE02")
        );
        assert_eq!(
            devnode_address("BTHENUM\\DEV_AABBCCDDEE01\\7&1234567&0&BLUETOOTHDEVICE_AABBCCDDEE01").as_deref(),
            Some("AABBCCDDEE01")
        );
    }

    #[test]
    fn wifi_profiles_only_for_personal_networks_with_a_valid_password() {
        let x = profile_xml_for("Café <5G>", Some("pass&word1"), 7, 4).unwrap();
        assert!(x.contains("<name>Café &lt;5G&gt;</name>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(x.contains("<keyMaterial>pass&amp;word1</keyMaterial>"));
        assert!(x.contains("<hex>436166C3A9203C35473E</hex>"));
        assert!(profile_xml_for("My Wi-Fi", Some("short"), 7, 4).is_none());
        assert!(profile_xml_for("Corp", Some("password123"), 6, 4).is_none());
        let open = profile_xml_for("Free", None, 1, 0).unwrap();
        assert!(open.contains("<authentication>open</authentication><encryption>none</encryption>"));
        assert!(!open.contains("sharedKey"));
    }

    #[test]
    fn core_windows_processes_are_never_offered_for_end_task() {
        assert!(is_system_process("csrss"));
        assert!(is_system_process("EXPLORER"));
        assert!(!is_system_process("chrome"));
    }
}
