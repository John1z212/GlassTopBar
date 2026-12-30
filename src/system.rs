use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{implement, w, Interface, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, FILETIME,
    GENERIC_READ, HANDLE, HWND, LPARAM, RECT, S_OK, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Media::Audio::{
    eCapture, eMultimedia, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IDataObject, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, POWERBROADCAST_SETTING,
    SYSTEM_POWER_STATUS,
};
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY,
    KEY_READ, KEY_SET_VALUE, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_QWORD,
    REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::{
    CreateEventW, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, SetEvent,
    WaitForMultipleObjects, INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHCreateDataObject, SHParseDisplayName, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextW, IsIconic, IsWindowVisible, PostMessageW, GWL_STYLE, SW_SHOWNORMAL, WS_CAPTION,
    WS_THICKFRAME,
};

/// The camera or the microphone: in use, its name, and the apps using it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceUse {
    pub active: bool,
    pub device: String,
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemStats {
    pub has_battery: bool,
    pub battery_percent: u8,
    pub is_charging: bool,
    /// Plugged in but not taking charge: full, or held at a charge limit (e.g. 80% smart charging).
    pub battery_held: bool,
    /// Windows' Energy saver (battery saver) is on.
    pub energy_saver: bool,
    pub cpu_percent: u8,
    pub ram_percent: u8,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub camera_active: bool,
    pub mic_active: bool,
    pub camera_use: DeviceUse,
    pub mic_use: DeviceUse,
}

impl Default for SystemStats {
    fn default() -> Self {
        Self {
            has_battery: false,
            battery_percent: 100,
            is_charging: true,
            battery_held: true,
            energy_saver: false,
            cpu_percent: 0,
            ram_percent: 0,
            ram_used_gb: 0.0,
            ram_total_gb: 0.0,
            camera_active: false,
            mic_active: false,
            camera_use: DeviceUse::default(),
            mic_use: DeviceUse::default(),
        }
    }
}

/// Safe Send+Sync wrapper around a Win32 auto-reset Event handle for zero-overhead thread wakeups.
struct WakeEvent(isize);

impl WakeEvent {
    fn new() -> Option<Self> {
        unsafe { CreateEventW(None, false, false, None).ok().map(|h| Self(h.0 as isize)) }
    }

    fn signal(&self) {
        if self.0 != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.0 as *mut _));
            }
        }
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.0 as *mut _)
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.0 as *mut _));
            }
            self.0 = 0;
        }
    }
}

pub struct SystemController {
    pub latest: Arc<Mutex<SystemStats>>,
    wake_event: Arc<WakeEvent>,
    pub active_flag: Arc<AtomicBool>,
    pub battery_flag: Arc<AtomicBool>,
    pub privacy_flag: Arc<AtomicBool>,
}

impl SystemController {
    pub fn trigger_refresh(&self) {
        self.wake_event.signal();
    }
}

#[derive(Default)]
struct CpuSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    initialized: bool,
}

impl CpuSampler {
    fn sample_percent(&mut self) -> u8 {
        fn ft_to_u64(ft: FILETIME) -> u64 {
            ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
        }
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
                return 0;
            }
        }
        let i = ft_to_u64(idle);
        let k = ft_to_u64(kernel);
        let u = ft_to_u64(user);

        if !self.initialized {
            self.prev_idle = i;
            self.prev_kernel = k;
            self.prev_user = u;
            self.initialized = true;
            return 0;
        }

        let d_idle = i.saturating_sub(self.prev_idle);
        let d_kernel = k.saturating_sub(self.prev_kernel);
        let d_user = u.saturating_sub(self.prev_user);
        self.prev_idle = i;
        self.prev_kernel = k;
        self.prev_user = u;

        let total = d_kernel.saturating_add(d_user);
        if total == 0 {
            return 0;
        }
        let busy = total.saturating_sub(d_idle);
        (((busy as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0)) as u8
    }
}

fn read_memory() -> (u8, f32, f32) {
    unsafe {
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut mem).is_ok() && mem.ullTotalPhys > 0 {
            let gb = 1024.0 * 1024.0 * 1024.0;
            let total_gb = ((mem.ullTotalPhys as f64 / gb) * 10.0).round() as f32 / 10.0;
            let used_bytes = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys);
            let used_gb = ((used_bytes as f64 / gb) * 10.0).round() as f32 / 10.0;
            let pct = mem.dwMemoryLoad.min(100) as u8;
            return (pct, used_gb, total_gb);
        }
    }
    (0, 0.0, 0.0)
}

/// Windows 11's Energy saver, as last announced to the window (see `watch_energy_saver`).
static ENERGY_SAVER: AtomicBool = AtomicBool::new(false);

/// GUID_ENERGY_SAVER_STATUS: 0 = off, 1 = standard, 2 = high savings. The older battery saver flag
/// stays 0 in the standard mode.
const ENERGY_SAVER_STATUS: windows::core::GUID =
    windows::core::GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

/// Has Windows send `hwnd` the Energy saver state, now and at every change.
pub fn watch_energy_saver(hwnd: HWND) {
    unsafe {
        let _ = RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &ENERGY_SAVER_STATUS,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
    }
}

/// Takes the setting a PBT_POWERSETTINGCHANGE message points to; true when it was Energy saver.
///
/// # Safety
/// `setting` must be null or the pointer that came with the message.
pub unsafe fn note_power_setting(setting: *const POWERBROADCAST_SETTING) -> bool {
    let Some(s) = setting.as_ref() else { return false };
    if s.PowerSetting != ENERGY_SAVER_STATUS || s.DataLength < 4 {
        return false;
    }
    let status = std::ptr::addr_of!((*setting).Data).cast::<u32>().read_unaligned();
    ENERGY_SAVER.store(status != 0, Ordering::Relaxed);
    true
}

/// Returns (has_battery, percent, plugged_in, held, energy_saver): `held` = plugged in but not
/// charging (full or paused at a charge limit such as 80% smart charging).
pub fn read_power() -> (bool, u8, bool, bool, bool) {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe {
        if GetSystemPowerStatus(&mut status).is_ok() {
            let no_battery = (status.BatteryFlag & 128) != 0 || status.BatteryLifePercent == 255;
            let has_battery = !no_battery;
            let percent = if has_battery {
                status.BatteryLifePercent.min(100)
            } else {
                100
            };
            let is_charging = status.ACLineStatus == 1;
            // BatteryFlag 8 = "charging"; plugged in without it = full / held at the charge limit.
            let held = is_charging && (status.BatteryFlag & 8) == 0;
            let saver = status.SystemStatusFlag == 1 || ENERGY_SAVER.load(Ordering::Relaxed);
            return (has_battery, percent, is_charging, held, saver);
        }
    }
    (false, 100, true, true, false)
}

fn read_reg_u64(hkey: HKEY, name: PCWSTR) -> Option<u64> {
    unsafe {
        let mut ty = REG_VALUE_TYPE::default();
        let mut val: u64 = 0;
        let mut size = std::mem::size_of::<u64>() as u32;
        if RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut ty),
            Some(&mut val as *mut u64 as *mut u8),
            Some(&mut size),
        )
        .is_ok()
            && ty == REG_QWORD
        {
            Some(val)
        } else {
            None
        }
    }
}

pub(crate) fn collect_running_exe_paths() -> Vec<String> {
    let mut pids = [0u32; 1024];
    let mut bytes_returned = 0u32;
    unsafe {
        if EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * std::mem::size_of::<u32>()) as u32,
            &mut bytes_returned,
        )
        .is_err()
        {
            return Vec::new();
        }
    }
    let count = (bytes_returned as usize / std::mem::size_of::<u32>()).min(pids.len());
    let mut paths = Vec::with_capacity(count);
    let mut buf = [0u16; 520];
    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    windows::core::PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                    && len > 0
                {
                    paths.push(String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase());
                }
                let _ = CloseHandle(handle);
            }
        }
    }
    paths
}

/// Fast zero-OpenProcess check for a visible Windows Camera UWP window (`ApplicationFrameWindow`).
fn is_windows_camera_window_visible() -> bool {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let found = &mut *(lparam.0 as *mut bool);
        if *found || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut cls = [0u16; 48];
        let clen = GetClassNameW(hwnd, &mut cls);
        if clen <= 0 {
            return BOOL(1);
        }
        const UWP_CLS: [u16; 22] = [
            b'A' as u16, b'p' as u16, b'p' as u16, b'l' as u16, b'i' as u16, b'c' as u16,
            b'a' as u16, b't' as u16, b'i' as u16, b'o' as u16, b'n' as u16, b'F' as u16,
            b'r' as u16, b'a' as u16, b'm' as u16, b'e' as u16, b'W' as u16, b'i' as u16,
            b'n' as u16, b'd' as u16, b'o' as u16, b'w' as u16,
        ];
        if cls[..clen as usize] != UWP_CLS {
            return BOOL(1);
        }
        let mut cloaked: i32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut i32 as *mut c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }
        let mut title_buf = [0u16; 64];
        let tlen = GetWindowTextW(hwnd, &mut title_buf);
        if tlen > 0 {
            let title = String::from_utf16_lossy(&title_buf[..tlen as usize]);
            if title.eq_ignore_ascii_case("Camera") || title == "Máy ảnh" || title == "相机" {
                *found = true;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// Adds to `apps` the apps that use the capability now: a packaged app by its name, a desktop
/// app (under `NonPackaged`, still running) by its file's description.
fn scan_consent_apps(parent: HKEY, depth: u8, running_exes: &mut Option<Vec<String>>, apps: &mut Vec<String>) {
    if depth > 1 {
        return;
    }
    unsafe {
        let mut idx = 0u32;
        let mut name_buf = [0u16; 256];
        loop {
            let mut name_len = name_buf.len() as u32;
            if RegEnumKeyExW(
                parent,
                idx,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            idx += 1;
            if name_len == 0 {
                continue;
            }
            let n = (name_len as usize).min(name_buf.len() - 1);
            name_buf[n] = 0;
            let sub_name = String::from_utf16_lossy(&name_buf[..n]);

            let mut sub_key = HKEY::default();
            if RegOpenKeyExW(parent, PCWSTR(name_buf.as_ptr()), 0, KEY_READ, &mut sub_key).is_err() {
                continue;
            }
            if depth == 0 && sub_name.eq_ignore_ascii_case("NonPackaged") {
                scan_consent_apps(sub_key, depth + 1, running_exes, apps);
            } else {
                let start = read_reg_u64(sub_key, w!("LastUsedTimeStart")).unwrap_or(0);
                // Missing LastUsedTimeStop on a newly started session means STILL ACTIVE (0)!
                let stop = read_reg_u64(sub_key, w!("LastUsedTimeStop")).unwrap_or(0);
                let name = if start == 0 || stop != 0 {
                    None
                } else if depth == 1 {
                    // A desktop app's key is its path; it may have ended without saying so.
                    let path = sub_name.replace('#', "\\");
                    let exes = running_exes.get_or_insert_with(collect_running_exe_paths);
                    let lower = path.to_ascii_lowercase();
                    exes.contains(&lower).then(|| exe_app_name(&path))
                } else {
                    Some(package_app_name(&sub_name))
                };
                if let Some(name) = name.filter(|n| !apps.contains(n)) {
                    apps.push(name);
                }
            }
            let _ = RegCloseKey(sub_key);
        }
    }
}

/// A packaged app's name from its family name: "Microsoft.WindowsCamera_8wekyb3d8bbwe" is
/// "Windows Camera".
fn package_app_name(family: &str) -> String {
    let id = family.split('_').next().unwrap_or(family);
    let last = id.rsplit('.').next().unwrap_or(id);
    let mut out = String::with_capacity(last.len() + 4);
    let mut prev_lower = false;
    for c in last.chars() {
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

/// A desktop app's name: its file's description ("Google Chrome"), else the file's name.
fn exe_app_name(path: &str) -> String {
    crate::shell_win::file_description(path).unwrap_or_else(|| {
        let file = path.rsplit('\\').next().unwrap_or(path);
        file.strip_suffix(".exe").or(file.strip_suffix(".EXE")).unwrap_or(file).to_string()
    })
}

/// The apps using the capability now (Windows CapabilityAccessManager, current user and machine).
fn capability_apps(path: PCWSTR, running_exes: &mut Option<Vec<String>>) -> Vec<String> {
    let mut apps = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(root, path, 0, KEY_READ, &mut hkey).is_ok() {
                scan_consent_apps(hkey, 0, running_exes, &mut apps);
                let _ = RegCloseKey(hkey);
            }
        }
    }
    apps
}

/// The default microphone: its name, and whether it records now (a live WASAPI capture
/// session), with the apps recording, by a persistent `IMMDeviceEnumerator`.
fn mic_capture(enumerator: &Option<IMMDeviceEnumerator>) -> (String, bool, Vec<String>) {
    let mut apps = Vec::new();
    let Some(enumerator) = enumerator else {
        return (String::new(), false, apps);
    };
    unsafe {
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eCapture, eMultimedia) else {
            return (String::new(), false, apps);
        };
        let name = crate::audio::device_name(&device);
        let Ok(mgr): Result<IAudioSessionManager2, _> = device.Activate(CLSCTX_ALL, None) else {
            return (name, false, apps);
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return (name, false, apps);
        };
        let mut active = false;
        for i in 0..sessions.GetCount().unwrap_or(0) {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                continue;
            }
            active = true;
            let pid = ctrl.cast::<IAudioSessionControl2>().and_then(|c| c.GetProcessId()).unwrap_or(0);
            if let Some(app) = process_path(pid).map(|p| exe_app_name(&p)).filter(|a| !apps.contains(a)) {
                apps.push(app);
            }
        }
        (name, active, apps)
    }
}

/// The full path of process `pid`'s file.
fn process_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut buf = [0u16; 520];
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok();
        let _ = CloseHandle(handle);
        (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The cameras' names ("Integrated Camera"), all of them: Windows doesn't say which one an app
/// uses.
fn camera_names() -> String {
    use windows::Devices::Enumeration::{DeviceClass, DeviceInformation};
    let Ok(found) = DeviceInformation::FindAllAsyncDeviceClass(DeviceClass::VideoCapture).and_then(|op| op.get()) else {
        return String::new();
    };
    let mut names: Vec<String> = Vec::new();
    for d in found {
        if d.IsEnabled().unwrap_or(false) {
            if let Ok(n) = d.Name().map(|n| n.to_string()) {
                if !n.is_empty() && !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names.join(", ")
}

const WEBCAM_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam");
const MIC_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone");

/// Camera and microphone in use: the green and orange dots, with what uses them. The cameras'
/// names are read again only when the camera turns on (`cams`).
fn read_privacy(enumerator: &Option<IMMDeviceEnumerator>, cams: &mut Option<String>) -> (DeviceUse, DeviceUse) {
    let mut running_exes: Option<Vec<String>> = None;
    let mut cam_apps = capability_apps(WEBCAM_KEY, &mut running_exes);
    if cam_apps.is_empty() && is_windows_camera_window_visible() {
        cam_apps.push(package_app_name("Microsoft.WindowsCamera"));
    }
    let mut mic_apps = capability_apps(MIC_KEY, &mut running_exes);
    let (mic_name, recording, recorders) = mic_capture(enumerator);
    for app in recorders {
        if !mic_apps.contains(&app) {
            mic_apps.push(app);
        }
    }
    let cam_on = !cam_apps.is_empty();
    if !cam_on {
        *cams = None;
    }
    let cam = DeviceUse {
        active: cam_on,
        device: if cam_on { cams.get_or_insert_with(camera_names).clone() } else { String::new() },
        apps: cam_apps,
    };
    let mic_on = recording || !mic_apps.is_empty();
    let mic = DeviceUse {
        active: mic_on,
        device: if mic_on { mic_name } else { String::new() },
        apps: if mic_on { mic_apps } else { Vec::new() },
    };
    (cam, mic)
}

/// Kernel event-driven watcher for Camera & Microphone CapabilityAccessManager registry keys.
/// Wakes the thread in <1ms with 0.00% idle CPU whenever any app activates/deactivates Cam or Mic!
struct ConsentRegWatcher {
    keys: Vec<HKEY>,
    event: HANDLE,
}

impl ConsentRegWatcher {
    fn new() -> Option<Self> {
        unsafe {
            let event = CreateEventW(None, false, false, None).ok()?;
            let mut keys = Vec::with_capacity(4);
            for (root, path) in [
                (HKEY_CURRENT_USER, WEBCAM_KEY),
                (HKEY_CURRENT_USER, MIC_KEY),
                (HKEY_LOCAL_MACHINE, WEBCAM_KEY),
                (HKEY_LOCAL_MACHINE, MIC_KEY),
            ] {
                let mut hkey = HKEY::default();
                if RegOpenKeyExW(root, path, 0, KEY_NOTIFY | KEY_READ, &mut hkey).is_ok() {
                    keys.push(hkey);
                }
            }
            if keys.is_empty() {
                let _ = CloseHandle(event);
                return None;
            }
            let w = Self { keys, event };
            w.rearm();
            Some(w)
        }
    }

    fn rearm(&self) {
        let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        for &hkey in &self.keys {
            unsafe {
                let _ = RegNotifyChangeKeyValue(hkey, true, filter, self.event, true);
            }
        }
    }

    fn event_handle(&self) -> HANDLE {
        self.event
    }
}

impl Drop for ConsentRegWatcher {
    fn drop(&mut self) {
        unsafe {
            for hkey in self.keys.drain(..) {
                let _ = RegCloseKey(hkey);
            }
            let _ = CloseHandle(self.event);
        }
    }
}

fn wide_eq_ascii(wide: &[u16], ascii: &str) -> bool {
    let b = ascii.as_bytes();
    if wide.len() != b.len() {
        return false;
    }
    wide.iter()
        .zip(b.iter())
        .all(|(&w, &c)| w == c as u16)
}

/// Detects whether a fullscreen game or video is currently covering the monitor where the Island lives.
/// Zero heap allocations!
pub fn is_fullscreen_app_active(self_hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == self_hwnd {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }

        // Ignore desktop, taskbar & shell host windows (0 heap allocs!)
        let mut cls_buf = [0u16; 64];
        let cls_len = GetClassNameW(fg, &mut cls_buf);
        if cls_len > 0 {
            let cls = &cls_buf[..cls_len as usize];
            if wide_eq_ascii(cls, "Progman")
                || wide_eq_ascii(cls, "WorkerW")
                || wide_eq_ascii(cls, "Shell_TrayWnd")
                || wide_eq_ascii(cls, "Shell_SecondaryTrayWnd")
                || wide_eq_ascii(cls, "NotifyIconOverflowWindow")
                || wide_eq_ascii(cls, "TaskListThumbnailWnd")
                || wide_eq_ascii(cls, "Windows.UI.Core.CoreWindow")
            {
                return false;
            }
        }

        // Ignore cloaked UWP background windows
        let mut cloaked: i32 = 0;
        if DwmGetWindowAttribute(
            fg,
            DWMWA_CLOAKED,
            &mut cloaked as *mut i32 as *mut c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return false;
        }

        // Only hide if the fullscreen app is on the SAME monitor as the bar
        let self_mon = MonitorFromWindow(self_hwnd, MONITOR_DEFAULTTONEAREST);
        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if self_mon != fg_mon {
            return false;
        }

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(fg_mon, &mut mi).as_bool() {
            return false;
        }

        let mut rc = RECT::default();
        if DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
            && GetWindowRect(fg, &mut rc).is_err()
        {
            return false;
        }

        let mon = mi.rcMonitor;
        let covers_mon = rc.left <= mon.left + 2
            && rc.top <= mon.top + 2
            && rc.right >= mon.right - 2
            && rc.bottom >= mon.bottom - 2;
        if !covers_mon || crate::shell_win::is_dock_window(fg) {
            return false;
        }

        let work = mi.rcWork;
        let has_visible_taskbar = work.left != mon.left
            || work.top != mon.top
            || work.right != mon.right
            || work.bottom != mon.bottom;
        if has_visible_taskbar {
            // Covering the taskbar area cleanly means true fullscreen (game / browser video / VLC)
            return true;
        }

        // If user has auto-hide taskbar enabled, distinguish true fullscreen from normal maximized window
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        (style & WS_CAPTION.0) == 0 || (style & WS_THICKFRAME.0) == 0
    }
}

const RUN_KEY_PATH: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("GlassTopBar");

/// True when the legacy `HKCU\...\Run` autostart value exists.
pub fn has_run_key_autostart() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let exists = RegQueryValueExW(hkey, RUN_VALUE_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

fn set_run_key(enable: bool, exe: &str) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, 0, KEY_SET_VALUE, &mut hkey).is_err() {
            return false;
        }
        let ok = if enable {
            if exe.is_empty() || exe.contains('"') || exe.contains('\0') {
                false
            } else {
                let cmd = format!("\"{exe}\"");
                let mut wide: Vec<u16> = cmd.encode_utf16().collect();
                wide.push(0);
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes)).is_ok()
            }
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            true
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

const LOGON_TASK_NAME: &str = "GlassTopBar";

/// `shutdown.exe` arguments. No `/f` (and a zero delay, as a longer one implies it): apps with
/// unsaved work can still stop it, like the Start menu's power button.
fn power_args(restart: bool) -> &'static [&'static str] {
    if restart {
        &["/r", "/t", "0"]
    } else {
        &["/s", "/hybrid", "/t", "0"]
    }
}

/// Shuts the PC down, or restarts it.
pub fn power_off(restart: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::var("SystemRoot")
        .map(|r| format!("{r}\\System32\\shutdown.exe"))
        .unwrap_or_else(|_| "shutdown.exe".to_string());
    let _ = std::process::Command::new(exe)
        .args(power_args(restart))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::var("SystemRoot")
        .map(|r| format!("{r}\\System32\\schtasks.exe"))
        .unwrap_or_else(|_| "schtasks.exe".to_string());
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Task Scheduler definition that starts the app the moment the user signs in. Unlike the
/// `Run` key it is not queued behind Explorer's startup-app batch, and it runs at normal
/// priority (4) instead of Task Scheduler's default below-normal 7.
fn logon_task_xml(exe: &str, user: &str) -> String {
    let dir = std::path::Path::new(exe)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (exe, user, dir) = (xml_escape(exe), xml_escape(user), xml_escape(&dir));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>GlassTopBar</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{exe}"</Command><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>
</Task>
"#
    )
}

fn create_logon_task(exe: &str) -> bool {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) if !u.is_empty() => format!("{d}\\{u}"),
        (_, Ok(u)) if !u.is_empty() => u,
        _ => return false,
    };
    let xml = logon_task_xml(exe, &user);
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let file = std::env::temp_dir().join(format!("glasstopbar-task-{}.xml", std::process::id()));
    if std::fs::write(&file, bytes).is_err() {
        return false;
    }
    let path = file.to_string_lossy().into_owned();
    let ok = schtasks(&["/create", "/tn", LOGON_TASK_NAME, "/xml", &path, "/f"]);
    let _ = std::fs::remove_file(&file);
    ok
}

/// Whether the logon task is still registered (a cleaner or antivirus may have removed it).
/// Spawns schtasks, so call it off the UI thread.
pub fn has_logon_task() -> bool {
    schtasks(&["/query", "/tn", LOGON_TASK_NAME])
}

/// Turns launch-at-sign-in on or off. On: registers the logon task (and drops the slower
/// `Run` value so the app isn't started twice), falling back to the `Run` value if the task
/// can't be created. Spawns schtasks, so call it off the UI thread.
pub fn set_start_with_windows(enable: bool) -> bool {
    let exe = std::env::current_exe()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    if enable {
        if exe.is_empty() {
            return false;
        }
        if create_logon_task(&exe) {
            let _ = set_run_key(false, &exe);
            return true;
        }
        set_run_key(true, &exe)
    } else {
        let _ = schtasks(&["/delete", "/tn", LOGON_TASK_NAME, "/f"]);
        set_run_key(false, &exe)
    }
}

/// Queries the internal laptop LCD panel brightness (`0..=100%`) directly via `\\.\LCD`
/// `IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS` (`<0.05 ms`, zero WMI/COM overhead).
/// Returns `None` on desktop PCs without an internal laptop panel.
pub fn read_laptop_brightness() -> Option<u8> {
    const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;
    #[repr(C)]
    #[derive(Default)]
    struct DisplayBrightness {
        display_policy: u8,
        ac_brightness: u8,
        dc_brightness: u8,
    }
    unsafe {
        let handle = CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let mut db = DisplayBrightness::default();
        let mut bytes_ret: u32 = 0;
        let ok = DeviceIoControl(
            handle,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            None,
            0,
            Some((&mut db as *mut DisplayBrightness).cast()),
            std::mem::size_of::<DisplayBrightness>() as u32,
            Some(&mut bytes_ret),
            None,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || bytes_ret < 3 {
            return None;
        }
        // display_policy bit 1 = AC, bit 2 = DC
        let val = if (db.display_policy & 0x02) != 0 && (db.display_policy & 0x01) == 0 {
            db.dc_brightness
        } else {
            db.ac_brightness
        };
        Some(val.min(100))
    }
}

/// Opens a file or folder path using the default Windows Shell handler.
pub fn open_file_path(path: &str) {
    if path.trim().is_empty() {
        return;
    }
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[implement(IDropSource)]
struct ShelfDropSource;

impl IDropSource_Impl for ShelfDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescape_pressed: BOOL,
        grf_key_state: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if fescape_pressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grf_key_state.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dw_effect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Initiates a native Windows Shell OLE drag-and-drop operation for a pinned file so users can
/// drag files out of the Island File Shelf straight into Discord, Zalo, Chrome, or Explorer.
pub fn start_file_drag_out(path: &str) -> bool {
    if path.trim().is_empty() || !std::path::Path::new(path).exists() {
        return false;
    }
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_err()
            || pidl.is_null()
        {
            return false;
        }
        // The shell data object wants the parent folder + a child ID relative to it (a full
        // path passed as a child of the Desktop gives drop targets an unreadable file list).
        let parent = windows::Win32::UI::Shell::ILClone(pidl as *const _);
        if parent.is_null() {
            CoTaskMemFree(Some(pidl.cast()));
            return false;
        }
        let _ = windows::Win32::UI::Shell::ILRemoveLastID(Some(parent));
        let child = windows::Win32::UI::Shell::ILFindLastID(pidl as *const _);
        let data_obj: Result<IDataObject, _> =
            SHCreateDataObject(Some(parent as *const _), Some(&[child as *const _]), None);
        windows::Win32::UI::Shell::ILFree(Some(parent as *const _));
        CoTaskMemFree(Some(pidl.cast()));
        let Ok(obj) = data_obj else {
            return false;
        };
        let src: IDropSource = ShelfDropSource.into();
        let mut effect = DROPEFFECT(0);
        let hr = DoDragDrop(&obj, &src, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect);
        hr == DRAGDROP_S_DROP || hr == S_OK
    }
}

pub fn start_system_monitor(
    hwnd_raw: isize,
    msg_id: u32,
    initially_sys_stats: bool,
    initially_battery: bool,
    initially_privacy: bool,
) -> SystemController {
    let latest = Arc::new(Mutex::new(SystemStats::default()));
    let wake_event = Arc::new(WakeEvent::new().expect("CreateEventW failed"));
    let active_flag = Arc::new(AtomicBool::new(initially_sys_stats));
    let battery_flag = Arc::new(AtomicBool::new(initially_battery));
    let privacy_flag = Arc::new(AtomicBool::new(initially_privacy));

    let latest_ref = latest.clone();
    let wake_ref = wake_event.clone();
    let active_ref = active_flag.clone();
    let battery_ref = battery_flag.clone();
    let privacy_ref = privacy_flag.clone();

    let _ = std::thread::Builder::new()
        .name("sys-monitor".to_string())
        .stack_size(256 * 1024)
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut sampler = CpuSampler::default();
            let mut audio_enum: Option<IMMDeviceEnumerator> = None;
            let mut audio_enum_tried = false;
            let mut reg_watcher: Option<ConsentRegWatcher> = None;
            let mut last: Option<SystemStats> = None;
            let mut last_priv_at: Option<std::time::Instant> = None;
            let mut cached_priv = (DeviceUse::default(), DeviceUse::default());
            let mut cams: Option<String> = None;
            let mut prev_want_sys = false;
            let mut force_priv = true;
            // Looks left, a second apart, after a wake: the "charging" flag can follow the plug late.
            let mut settle = 0u8;

            loop {
                let want_sys = active_ref.load(Ordering::Relaxed);
                let want_bat = battery_ref.load(Ordering::Relaxed);
                let want_priv = privacy_ref.load(Ordering::Relaxed);

                if !want_sys && prev_want_sys {
                    sampler = CpuSampler::default();
                }
                prev_want_sys = want_sys;

                if want_priv {
                    if !audio_enum_tried {
                        audio_enum_tried = true;
                        audio_enum = unsafe {
                            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()
                        };
                    }
                    if reg_watcher.is_none() {
                        reg_watcher = ConsentRegWatcher::new();
                        force_priv = true;
                    }
                } else {
                    reg_watcher = None;
                    cached_priv = Default::default();
                    last_priv_at = None;
                }

                if want_sys || want_bat || want_priv {
                    let now = std::time::Instant::now();
                    let (has_battery, battery_percent, is_charging, battery_held, energy_saver) = if want_bat || want_sys {
                        // Read every time (one cheap call): a kept value would go out with the next
                        // CPU/RAM reading and undo the plug/unplug the window has already shown.
                        read_power()
                    } else {
                        (false, 100, true, true, false)
                    };
                    let (cpu_percent, ram_percent, ram_used_gb, ram_total_gb) = if want_sys {
                        let cpu = sampler.sample_percent();
                        let (rp, ru, rt) = read_memory();
                        (cpu, rp, ru, rt)
                    } else {
                        (0, 0, 0.0, 0.0)
                    };
                    let (camera_use, mic_use) = if want_priv {
                        let priv_interval = if reg_watcher.is_some() { 15 } else { 3 };
                        let priv_due = force_priv
                            || last_priv_at
                                .map(|t| {
                                    now.duration_since(t)
                                        >= std::time::Duration::from_secs(priv_interval)
                                })
                                .unwrap_or(true);
                        if priv_due {
                            cached_priv = read_privacy(&audio_enum, &mut cams);
                            last_priv_at = Some(now);
                            force_priv = false;
                        }
                        cached_priv.clone()
                    } else {
                        Default::default()
                    };

                    let stats = SystemStats {
                        has_battery,
                        battery_percent,
                        is_charging,
                        battery_held,
                        energy_saver,
                        cpu_percent,
                        ram_percent,
                        ram_used_gb,
                        ram_total_gb,
                        camera_active: camera_use.active,
                        mic_active: mic_use.active,
                        camera_use,
                        mic_use,
                    };
                    if last.as_ref() != Some(&stats) {
                        last = Some(stats.clone());
                        if let Ok(mut g) = latest_ref.lock() {
                            *g = stats;
                        }
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                msg_id,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }

                // Event-driven kernel wait!
                let wait_ms: u32 = if want_sys {
                    1_400
                } else if want_priv {
                    if reg_watcher.is_some() { 15_000 } else { 3_000 }
                } else if want_bat {
                    60_000
                } else {
                    INFINITE
                };
                let wait_ms = if settle > 0 && want_bat {
                    settle -= 1;
                    wait_ms.min(1_000)
                } else {
                    wait_ms
                };

                unsafe {
                    if let Some(ref watcher) = reg_watcher {
                        let handles = [wake_ref.raw(), watcher.event_handle()];
                        let res = WaitForMultipleObjects(&handles, false, wait_ms);
                        if res.0 == 0 {
                            settle = 5;
                            force_priv = true;
                        } else if res.0 == 1 {
                            watcher.rearm();
                            force_priv = true;
                        }
                    } else {
                        let handles = [wake_ref.raw()];
                        let res = WaitForMultipleObjects(&handles, false, wait_ms);
                        if res.0 == 0 {
                            settle = 5;
                            force_priv = true;
                        }
                    }
                }
            }
        });

    SystemController {
        latest,
        wake_event,
        active_flag,
        battery_flag,
        privacy_flag,
    }
}
