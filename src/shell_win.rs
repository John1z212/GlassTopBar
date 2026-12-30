// GlassTopBar: Windows shell services for the Top Bar, on one background thread:
// - the active window (title + app icon) for the bar's left side,
// - a notification-area (tray) host: a hidden `Shell_TrayWnd` placed ahead of Explorer's, so
//   `Shell_NotifyIcon` reaches it first; every message is handed down to the next one below, in
//   the end Explorer's taskbar, which keeps working exactly as before (and simply takes over again
//   when the app exits),
// - the toast-banner guard (`wpn_win`, its own thread): Windows' own banners off while the app
//   shows notifications itself,
// - Zalo, which shows its own popup windows instead of Windows toasts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING, PCWSTR, PWSTR, GUID};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, HANDLE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EnumChildWindows, EnumWindows, FindWindowExW, GetAncestor, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetShellWindow, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, KillTimer, PostMessageW,
    PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW, SendMessageTimeoutW,
    SendNotifyMessageW, SetTimer, SetWindowPos, TranslateMessage, EVENT_OBJECT_NAMECHANGE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GWL_EXSTYLE, HICON, HWND_BROADCAST,
    HWND_TOPMOST, MSG, SMTO_ABORTIFHUNG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_COMMAND, WM_CONTEXTMENU, WM_GETICON, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::notifications::NotifBanner;
use crate::popup_veil;
use crate::widgets::{ActiveWindow, TrayItem};

/// What changed since the UI last looked (bits of `ShellCtrl::take_changes`).
pub const CHANGED_ACTIVE: u32 = 1;
pub const CHANGED_TRAY: u32 = 2;
pub const CHANGED_ZALO: u32 = 4;
/// The menu of a tray icon right-clicked in the popup is done with (`ShellCtrl::tray_click`).
pub const CHANGED_MENU_DONE: u32 = 8;

/// Size the tray popup draws icons at (DIPs, as Windows' own tray); icons are resampled to that
/// many screen pixels here, so they are drawn 1:1. ui.rs uses the same number.
const TRAY_ICON_DIP: u32 = 16;

/// Tray click kinds (`ShellCtrl::tray_click`).
pub const CLICK_RIGHT: u8 = 1;
pub const CLICK_DOUBLE: u8 = 2;

const WM_COPYDATA: u32 = 0x004A;
const TRAY_SIGNATURE: u32 = 0x3475_3423;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
const NIN_SELECT: u32 = WM_USER;

const TIMER_RAISE: usize = 1;
const TIMER_ZALO: usize = 2;
const TIMER_ANNOUNCE: usize = 3;
const TIMER_ANNOUNCE_AGAIN: usize = 4;
const TIMER_MENU: usize = 5;
const TIMER_FLYOUT: usize = 6;
/// To the tray window: watch for the clicked app's flyout for a moment (`Shared::flyout`).
const WM_SHELL_FLYOUT: u32 = 0x8000 + 0x3A2;
/// To the tray window: start watching the open tray menu (`Shared::menu`).
const WM_SHELL_MENU: u32 = 0x8000 + 0x3A1;

/// `NOTIFYICONDATAW` as `Shell_NotifyIcon` sends it to the taskbar: handles are 32-bit there.
#[repr(C)]
#[derive(Clone, Copy)]
struct Nid32 {
    cb_size: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TrayData {
    signature: u32,
    message: u32,
    nid: Nid32,
}

#[repr(C)]
struct CopyData {
    dw_data: usize,
    cb_data: u32,
    lp_data: *const u8,
}

struct Icon {
    key: u64,
    hwnd: u32,
    uid: u32,
    callback: u32,
    version: u32,
    tip: String,
    hidden: bool,
    png: Option<Arc<Vec<u8>>>,
    icon_id: u64,
    pid: u32,
}

struct Shared {
    ui_hwnd: isize,
    msg: u32,
    pending: AtomicU32,
    active: Mutex<Option<ActiveWindow>>,
    icons: Mutex<Vec<Icon>>,
    /// The latest Zalo message.
    zalo: Mutex<Option<NotifBanner>>,
    thread_id: AtomicU32,
    tray_hwnd: AtomicIsize,
    icon_seq: AtomicU64,
    fallback: Mutex<Vec<Fallback>>,
    /// The app whose tray menu was opened from the popup, and when.
    menu: Mutex<Option<(u32, Instant)>>,
    /// A tray icon was clicked here at this point (screen pixels): a panel its app opens at the
    /// taskbar's corner is moved under it (`flyout_shown`).
    flyout: Mutex<Option<(i32, i32)>>,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

fn shared() -> Option<&'static Arc<Shared>> {
    SHARED.get()
}

impl Shared {
    fn changed(&self, bit: u32) {
        if self.pending.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(self.ui_hwnd as *mut _),
                    self.msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub struct ShellCtrl {
    join: Option<std::thread::JoinHandle<()>>,
    guard: crate::wpn_win::GuardCtrl,
}

pub fn start(ui_hwnd: isize, msg: u32, guard_banners: bool) -> ShellCtrl {
    let sh = Arc::new(Shared {
        ui_hwnd,
        msg,
        pending: AtomicU32::new(0),
        active: Mutex::new(None),
        icons: Mutex::new(Vec::new()),
        zalo: Mutex::new(None),
        thread_id: AtomicU32::new(0),
        tray_hwnd: AtomicIsize::new(0),
        icon_seq: AtomicU64::new(1),
        fallback: Mutex::new(Vec::new()),
        menu: Mutex::new(None),
        flyout: Mutex::new(None),
    });
    let _ = SHARED.set(sh);
    let join = std::thread::Builder::new()
        .name("bar-shell".to_string())
        .stack_size(512 * 1024)
        .spawn(thread_main)
        .ok();
    ShellCtrl {
        join,
        guard: crate::wpn_win::start(guard_banners),
    }
}

impl ShellCtrl {
    pub fn take_changes(&self) -> u32 {
        shared().map_or(0, |s| s.pending.swap(0, Ordering::AcqRel))
    }

    pub fn active(&self) -> Option<ActiveWindow> {
        shared().and_then(|s| s.active.lock().ok().and_then(|a| a.clone()))
    }

    pub fn tray_items(&self) -> Vec<TrayItem> {
        let Some(s) = shared() else {
            return Vec::new();
        };
        let me = unsafe { GetCurrentProcessId() };
        let mut items: Vec<TrayItem> = s
            .icons
            .lock()
            .map(|v| {
                v.iter()
                    .filter(|i| !i.hidden && i.pid != me && (i.png.is_some() || !i.tip.is_empty()))
                    .map(|i| TrayItem {
                        key: i.key,
                        tip: i.tip.clone(),
                        icon: i.png.clone(),
                        icon_id: i.icon_id,
                        exe: process_path(i.pid).map(|p| file_name(&p)).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(v) = s.fallback.lock() {
            items.extend(v.iter().map(|f| TrayItem {
                key: f.key,
                tip: f.tip.clone(),
                icon: f.png.clone(),
                icon_id: f.icon_id,
                exe: file_name(&f.exe),
            }));
        }
        items
    }

    pub fn take_zalo(&self) -> Option<NotifBanner> {
        shared().and_then(|s| s.zalo.lock().ok().and_then(|mut z| z.take()))
    }

    /// Sends a click on a tray icon to its app, the way the taskbar does. `anchor` = cursor
    /// position in screen pixels.
    pub fn tray_click(&self, key: u64, click: u8, anchor: (i32, i32)) {
        let Some(s) = shared() else { return };
        let found = s.icons.lock().ok().and_then(|v| {
            v.iter()
                .find(|i| i.key == key)
                .map(|i| (i.hwnd, i.uid, i.callback, i.version, i.pid))
        });
        let Some((hwnd, uid, callback, version, pid)) = found else {
            // A stand-in (see `refresh_fallback`): it has no menu, a click opens the app.
            let app = s.fallback.lock().ok().and_then(|v| {
                v.iter().find(|f| f.key == key).map(|f| (f.pids.clone(), f.exe.clone()))
            });
            if let Some((pids, exe)) = app {
                if click != CLICK_RIGHT {
                    open_fallback_app(&pids, &exe);
                }
            }
            return;
        };
        let owner = HWND(hwnd as usize as *mut _);
        unsafe {
            if !IsWindow(owner).as_bool() {
                if let Ok(mut v) = s.icons.lock() {
                    v.retain(|i| i.key != key);
                }
                s.changed(CHANGED_TRAY);
                return;
            }
            if callback == 0 {
                return;
            }
            // The app may bring its window / menu to the front.
            let _ = AllowSetForegroundWindow(pid);
            if let Ok(mut f) = s.flyout.lock() {
                *f = Some(anchor);
            }
            let _ = PostMessageW(
                HWND(s.tray_hwnd.load(Ordering::Acquire) as *mut _),
                WM_SHELL_FLYOUT,
                WPARAM(0),
                LPARAM(0),
            );
            let send = |m: u32| {
                let (wp, lp) = if version >= 4 {
                    let x = anchor.0 as i16 as u16 as usize;
                    let y = anchor.1 as i16 as u16 as usize;
                    (x | (y << 16), (m as usize & 0xFFFF) | ((uid as usize & 0xFFFF) << 16))
                } else {
                    (uid as usize, m as usize)
                };
                let _ = SendNotifyMessageW(owner, callback, WPARAM(wp), LPARAM(lp as isize));
            };
            match click {
                CLICK_RIGHT => {
                    if let Ok(mut m) = s.menu.lock() {
                        *m = Some((pid, Instant::now()));
                    }
                    let _ = PostMessageW(
                        HWND(s.tray_hwnd.load(Ordering::Acquire) as *mut _),
                        WM_SHELL_MENU,
                        WPARAM(0),
                        LPARAM(0),
                    );
                    send(WM_RBUTTONDOWN);
                    send(WM_RBUTTONUP);
                    if version >= 3 {
                        send(WM_CONTEXTMENU);
                    }
                }
                CLICK_DOUBLE => {
                    send(WM_LBUTTONDBLCLK);
                    send(WM_LBUTTONUP);
                }
                _ => {
                    send(WM_LBUTTONDOWN);
                    send(WM_LBUTTONUP);
                    if version >= 3 {
                        send(NIN_SELECT);
                    }
                }
            }
        }
    }

    /// Windows' own toast banners off (the app shows them) or back on.
    pub fn set_banner_guard(&self, on: bool) {
        self.guard.set(on);
    }

    /// Stops the thread: the tray host goes away (Explorer has every icon) and the banners are
    /// restored.
    pub fn shutdown(&mut self) {
        if let Some(join) = self.join.take() {
            if let Some(s) = shared() {
                let tid = s.thread_id.load(Ordering::Acquire);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                }
            }
            let _ = join.join();
        }
        self.guard.shutdown();
    }
}

// ---------------------------------------------------------------- thread

/// A Zalo popup to read.
struct ZaloPopup {
    hwnd: HWND,
    due: Instant,
    /// Tries so far, or `ZALO_WATCH`.
    tries: u8,
    shown: Instant,
}
type ZaloPending = Vec<ZaloPopup>;
/// In place of a try count: the popup was read, watch it for another message.
const ZALO_WATCH: u8 = u8::MAX;
/// A popup that could not be read is given back after this, even if Zalo is only busy.
const ZALO_UNREAD: Duration = Duration::from_secs(5);
/// Nothing read after waiting this long: Zalo is busy (its main window opens or is minimized).
const ZALO_BUSY: Duration = Duration::from_millis(300);

struct Local {
    tray: HWND,
    fg: HWND,
    name_hook: HWINEVENTHOOK,
    name_pid: u32,
    icon_cache: HashMap<String, Option<Arc<Vec<u8>>>>,
    icon_px: i32,
    zalo_hook: HWINEVENTHOOK,
    zalo_proc: HANDLE,
    zalo_main: HWND,
    zalo_exe: String,
    zalo_pending: ZaloPending,
    /// Icons reloaded from their files (`resource_icon_png`), by file, resource and size.
    res_icons: HashMap<String, Option<Arc<Vec<u8>>>>,
    zalo_seen: HashMap<isize, u64>,
    zalo_seq: u64,
    ticks: u32,
    flyout_hook: HWINEVENTHOOK,
    flyout_fg_hook: HWINEVENTHOOK,
}

impl Local {
    fn new(tray: HWND, icon_px: i32) -> Self {
        Self {
            tray,
            fg: HWND::default(),
            name_hook: HWINEVENTHOOK::default(),
            name_pid: 0,
            icon_cache: HashMap::new(),
            icon_px,
            zalo_hook: HWINEVENTHOOK::default(),
            zalo_proc: HANDLE::default(),
            zalo_main: HWND::default(),
            zalo_exe: String::new(),
            zalo_pending: Vec::new(),
            res_icons: HashMap::new(),
            zalo_seen: HashMap::new(),
            zalo_seq: 0,
            ticks: 0,
            flyout_hook: HWINEVENTHOOK::default(),
            flyout_fg_hook: HWINEVENTHOOK::default(),
        }
    }
}

thread_local! {
    static LOCAL: RefCell<Option<Local>> = const { RefCell::new(None) };
}

/// The DPI the bar is drawn at (its monitor's), which icons are sized for: the system DPI can
/// differ (it is fixed at sign-in), and an icon made for it would be stretched, hence blurry.
fn ui_dpi() -> u32 {
    let ui = shared().map_or(0, |s| unsafe {
        windows::Win32::UI::HiDpi::GetDpiForWindow(HWND(s.ui_hwnd as *mut _))
    });
    if ui > 0 {
        ui
    } else {
        unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96)
    }
}

fn with_local<R>(f: impl FnOnce(&mut Local) -> R) -> Option<R> {
    LOCAL.with(|l| l.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn thread_main() {
    let Some(sh) = shared() else { return };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        sh.thread_id.store(GetCurrentThreadId(), Ordering::Release);
    }
    let dpi = ui_dpi();
    let tray = unsafe { create_tray_window() }.unwrap_or_default();
    sh.tray_hwnd.store(tray.0 as isize, Ordering::Release);
    LOCAL.with(|l| {
        *l.borrow_mut() = Some(Local::new(tray, ((16 * dpi).div_ceil(96)) as i32))
    });
    let fg_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    unsafe {
        foreground_changed(GetForegroundWindow());
    }
    if !tray.is_invalid() {
        unsafe {
            raise_tray();
            let _ = SetTimer(tray, TIMER_RAISE, 500, None);
            // Announced a moment later: the bar's AppBar registration at startup makes Explorer
            // raise its taskbar, and icons re-added then would go to Explorer only.
            let _ = SetTimer(tray, TIMER_ANNOUNCE, 1500, None);
            // Once more for apps that were still starting (or busy) the first time.
            let _ = SetTimer(tray, TIMER_ANNOUNCE_AGAIN, 8000, None);
        }
    }
    // What a run that was ended with its watchdog left out of sight.
    popup_veil::give_back_all(0);
    zalo_refresh();

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        let _ = UnhookWinEvent(fg_hook);
        with_local(|l| {
            if !l.name_hook.is_invalid() {
                let _ = UnhookWinEvent(l.name_hook);
            }
            if !l.zalo_hook.is_invalid() {
                let _ = UnhookWinEvent(l.zalo_hook);
            }
            if !l.zalo_proc.is_invalid() {
                let _ = CloseHandle(l.zalo_proc);
            }
        });
        popup_veil::give_back_all(GetCurrentProcessId());
        sh.tray_hwnd.store(0, Ordering::Release);
        if !tray.is_invalid() {
            let _ = DestroyWindow(tray);
        }
        CoUninitialize();
    }
}

unsafe extern "system" fn event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_invalid() || id_object != 0 || id_child != 0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        foreground_changed(hwnd);
        raise_tray();
    } else if event == EVENT_OBJECT_NAMECHANGE {
        if with_local(|l| l.fg == hwnd).unwrap_or(false) {
            publish_active(hwnd);
        }
    } else if event == EVENT_OBJECT_SHOW {
        zalo_window_shown(hwnd);
    }
}

// ---------------------------------------------------------------- active window

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn title_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())]).trim().to_string()
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

/// `C:\\dir\\app.exe` → `app.exe`.
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn file_stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// Whether the window belongs to the companion dock app, which this app never takes for another
/// app's. Its own window classes all start with `TaskbarDock`; the plain windows it has besides
/// are known by the process of its `TaskbarDockHost`.
pub fn is_dock_window(hwnd: HWND) -> bool {
    struct Find {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        f.found = class_starts_with(h, "TaskbarDockHost") && pid_of(h) == f.pid;
        BOOL(!f.found as i32)
    }
    if class_starts_with(hwnd, "TaskbarDock") {
        return true;
    }
    let mut f = Find { pid: pid_of(hwnd), found: false };
    if f.pid != 0 {
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Find as isize));
        }
    }
    f.found
}

pub fn class_starts_with(hwnd: HWND, prefix: &str) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    n >= prefix.len() && prefix.bytes().zip(buf).all(|(p, c)| c == p as u16)
}

/// Windows the label ignores: switching to them leaves it as it was.
fn is_transient_class(cls: &str) -> bool {
    matches!(
        cls,
        "XamlExplorerHostIslandWindow"
            | "ForegroundStaging"
            | "MultitaskingViewFrame"
            | "TopLevelWindowForOverflowXamlIsland"
            | "NotifyIconOverflowWindow"
            | "#32768"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
    )
}

fn foreground_changed(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let cls = class_of(hwnd);
    if is_transient_class(&cls) || is_dock_window(hwnd) {
        return;
    }
    let pid = pid_of(hwnd);
    with_local(|l| {
        l.fg = hwnd;
        if l.name_pid != pid {
            unsafe {
                if !l.name_hook.is_invalid() {
                    let _ = UnhookWinEvent(l.name_hook);
                }
                // Title changes of this app only (a system-wide name hook would wake up on
                // every accessible object that is renamed anywhere).
                l.name_hook = SetWinEventHook(
                    EVENT_OBJECT_NAMECHANGE,
                    EVENT_OBJECT_NAMECHANGE,
                    None,
                    Some(event_proc),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
            }
            l.name_pid = pid;
        }
    });
    if matches!(cls.as_str(), "Progman" | "WorkerW") {
        set_active(None);
    } else {
        publish_active(hwnd);
    }
}

fn set_active(a: Option<ActiveWindow>) {
    let Some(sh) = shared() else { return };
    let changed = sh
        .active
        .lock()
        .map(|mut cur| {
            if *cur != a {
                *cur = a;
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
    if changed {
        sh.changed(CHANGED_ACTIVE);
    }
}

fn publish_active(hwnd: HWND) {
    let title = title_of(hwnd);
    let pid = pid_of(hwnd);
    let mut path = process_path(pid).unwrap_or_default();
    // Store apps run inside ApplicationFrameHost: the real app owns the inner CoreWindow.
    if file_stem(&path).eq_ignore_ascii_case("ApplicationFrameHost") {
        if let Some(inner) = frame_host_app_pid(hwnd, pid) {
            path = process_path(inner).unwrap_or(path);
        }
    }
    let title = if title.is_empty() {
        file_stem(&path).to_string()
    } else {
        title
    };
    if title.is_empty() {
        return;
    }
    let icon = with_local(|l| {
        let px = l.icon_px;
        l.icon_cache
            .entry(path.clone())
            .or_insert_with(|| {
                (!path.is_empty())
                    .then(|| crate::notifications::file_icon_png(&path, px))
                    .flatten()
                    .or_else(|| window_icon_png(hwnd))
            })
            .clone()
    })
    .flatten();
    set_active(Some(ActiveWindow {
        title,
        app: path,
        icon,
    }));
}

fn frame_host_app_pid(frame: HWND, frame_pid: u32) -> Option<u32> {
    struct Ctx {
        frame_pid: u32,
        found: u32,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let c = &mut *(lp.0 as *mut Ctx);
        let pid = pid_of(h);
        if pid != c.frame_pid && class_of(h) == "Windows.UI.Core.CoreWindow" {
            c.found = pid;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut c = Ctx { frame_pid, found: 0 };
    unsafe {
        let _ = EnumChildWindows(frame, Some(cb), LPARAM(&mut c as *mut Ctx as isize));
    }
    (c.found != 0).then_some(c.found)
}

/// The window's own small icon (what its taskbar button shows), as PNG.
fn window_icon_png(hwnd: HWND) -> Option<Arc<Vec<u8>>> {
    const ICON_SMALL2: usize = 2;
    let mut res = 0usize;
    unsafe {
        let r = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_SMALL2),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            150,
            Some(&mut res),
        );
        if r.0 == 0 || res == 0 {
            return None;
        }
    }
    let dpi = ui_dpi();
    icon_png_sharp(HICON(res as *mut _), (16 * dpi).div_ceil(96))
}

/// An icon as PNG at `px`. An icon an app loaded from a file's resources (most are) is loaded
/// again from that resource at exactly `px`: files carry bigger versions, so a 16 px icon from
/// a DPI-unaware app is not blown up into a blurry one.
fn icon_png_sharp(hicon: HICON, px: u32) -> Option<Arc<Vec<u8>>> {
    resource_icon_png(hicon, px).or_else(|| crate::notifications::hicon_png_crisp(hicon, px))
}

fn resource_icon_png(hicon: HICON, px: u32) -> Option<Arc<Vec<u8>>> {
    use windows::Win32::Foundation::{FreeLibrary, HINSTANCE};
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::System::LibraryLoader::{
        LoadLibraryExW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfoExW, LoadImageW, ICONINFOEXW, IMAGE_FLAGS, IMAGE_ICON,
    };
    if hicon.is_invalid() {
        return None;
    }
    let (module, res_id, res_name) = unsafe {
        let mut info = ICONINFOEXW {
            cbSize: std::mem::size_of::<ICONINFOEXW>() as u32,
            ..Default::default()
        };
        let ok = GetIconInfoExW(hicon, &mut info).as_bool();
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask);
        }
        if !ok {
            return None;
        }
        (wide_str(&info.szModName), info.wResID, info.szResName)
    };
    // Only a full path: a bare module name would be searched for, not the app's own file.
    if !module.contains('\\') || (res_id == 0 && res_name[0] == 0) {
        return None;
    }
    let key = format!("{module}|{res_id}|{}|{px}", wide_str(&res_name));
    if let Some(hit) = with_local(|l| l.res_icons.get(&key).cloned()).flatten() {
        return hit;
    }
    let png = unsafe {
        let lib = LoadLibraryExW(
            &HSTRING::from(module.as_str()),
            None,
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
        .ok();
        lib.and_then(|lib| {
            let name = if res_id != 0 {
                PCWSTR(res_id as usize as *const u16)
            } else {
                PCWSTR(res_name.as_ptr())
            };
            let h = LoadImageW(HINSTANCE(lib.0), name, IMAGE_ICON, px as i32, px as i32, IMAGE_FLAGS(0)).ok();
            let _ = FreeLibrary(lib);
            let h = HICON(h?.0);
            let png = crate::notifications::hicon_png(h, px);
            let _ = DestroyIcon(h);
            png
        })
    };
    with_local(|l| {
        if l.res_icons.len() > 128 {
            l.res_icons.clear();
        }
        l.res_icons.insert(key, png.clone());
    });
    png
}

// ---------------------------------------------------------------- tray host

/// Every `Shell_TrayWnd`, the topmost first: Explorer's, ours and those of other tray hosts.
fn tray_windows() -> Vec<HWND> {
    let next = |prev| unsafe { FindWindowExW(HWND::default(), prev, w!("Shell_TrayWnd"), PCWSTR::null()) };
    std::iter::successors(next(HWND::default()).ok(), |h| next(*h).ok()).take(16).collect()
}

/// Explorer's own taskbar among them.
fn explorers(windows: &[HWND]) -> Option<HWND> {
    let shell = pid_of(unsafe { GetShellWindow() });
    windows.iter().copied().find(|h| shell != 0 && pid_of(*h) == shell)
}

pub fn real_taskbar() -> Option<HWND> {
    explorers(&tray_windows())
}

/// Whether the tray host has to climb: only past Explorer's taskbar. Another host above it hands
/// down all it hears, and two that both want to be first would push each other for ever.
fn must_climb<T: PartialEq>(windows: &[T], ours: T, real: T) -> bool {
    windows.iter().find(|h| **h == ours || **h == real) == Some(&real)
}

/// Who gets what the tray host hears: the next one below, never one above (that would send it
/// round for ever). Explorer's taskbar if there is none, as while the host is lowered.
fn next_down<T: PartialEq + Copy>(windows: &[T], ours: T, real: Option<T>) -> Option<T> {
    windows.iter().copied().skip_while(|h| *h != ours).nth(1).or(real)
}

unsafe fn create_tray_window() -> Option<HWND> {
    let hinst = GetModuleHandleW(None).ok()?;
    let class = w!("Shell_TrayWnd");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(tray_proc),
        hInstance: hinst.into(),
        lpszClassName: class,
        ..Default::default()
    };
    if RegisterClassExW(&wc) == 0 {
        return None;
    }
    let mut rc = RECT::default();
    if let Some(real) = real_taskbar() {
        let _ = GetWindowRect(real, &mut rc);
    }
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        class,
        PCWSTR::null(),
        WS_POPUP,
        rc.left,
        rc.top,
        rc.right - rc.left,
        rc.bottom - rc.top,
        None,
        None,
        hinst,
        None,
    )
    .ok()
}

/// Runs `f` with Explorer's taskbar as the first `Shell_TrayWnd`: AppBar messages sent through
/// the tray host from this process are not applied, so they must reach Explorer directly.
pub fn with_explorer_first<R>(f: impl FnOnce() -> R) -> R {
    let ours = shared().map_or(HWND::default(), |s| HWND(s.tray_hwnd.load(Ordering::Acquire) as *mut _));
    let real = real_taskbar().unwrap_or_default();
    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
    let lowered = !ours.is_invalid()
        && !real.is_invalid()
        && unsafe { SetWindowPos(ours, real, 0, 0, 0, 0, flags).is_ok() };
    let r = f();
    if lowered {
        unsafe {
            let _ = SetWindowPos(ours, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
    }
    r
}

/// Keeps the tray host above Explorer's taskbar in the Z-order (`Shell_NotifyIcon` finds the first
/// `Shell_TrayWnd`), with the taskbar's rectangle for apps that read it.
fn raise_tray() {
    let Some(sh) = shared() else { return };
    let ours = HWND(sh.tray_hwnd.load(Ordering::Acquire) as *mut _);
    let windows = tray_windows();
    let Some(real) = explorers(&windows).filter(|_| !ours.is_invalid()) else { return };
    let mut want = RECT::default();
    let mut have = RECT::default();
    unsafe {
        let _ = GetWindowRect(real, &mut want);
        let _ = GetWindowRect(ours, &mut have);
    }
    let mut flags = SWP_NOACTIVATE;
    if want == have {
        flags |= SWP_NOMOVE | SWP_NOSIZE;
    }
    if !must_climb(&windows, ours, real) {
        flags |= SWP_NOZORDER;
    }
    if flags != SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER {
        let (w, h) = (want.right - want.left, want.bottom - want.top);
        let _ = unsafe { SetWindowPos(ours, HWND_TOPMOST, want.left, want.top, w, h, flags) };
    }
}

fn forward(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
    let ours = HWND(shared()?.tray_hwnd.load(Ordering::Acquire) as *mut _);
    let windows = tray_windows();
    let to = next_down(&windows, ours, explorers(&windows))?;
    let mut res = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(to, msg, wparam, lparam, SMTO_ABORTIFHUNG, 3000, Some(&mut res))
    };
    (ok.0 != 0).then_some(res as isize)
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let cds = lparam.0 as *const CopyData;
            let tray_msg = if cds.is_null() { None } else { read_tray_data(&*cds) };
            let res = forward(msg, wparam, lparam);
            match tray_msg {
                Some((m, nid)) => {
                    let ours = apply_tray_message(m, &nid, res != Some(0));
                    // Explorer refuses a second NIM_ADD for an icon it already has (the apps
                    // re-adding theirs for this host): that one succeeded here.
                    let r = match res {
                        Some(0) if m == NIM_ADD && ours => 1,
                        Some(r) => r,
                        None => ours as isize,
                    };
                    LRESULT(r)
                }
                None => LRESULT(res.unwrap_or(0)),
            }
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_RAISE => {
                    raise_tray();
                    let tick = with_local(|l| {
                        l.ticks = l.ticks.wrapping_add(1);
                        l.ticks
                    })
                    .unwrap_or(0);
                    if tick % 10 == 0 {
                        zalo_refresh();
                        prune_dead_icons();
                    }
                    // After the second announcement (8 s) has had its answers, then every 30 s.
                    if tick == 24 || tick % 60 == 0 {
                        refresh_fallback();
                    }
                }
                TIMER_ZALO => zalo_read_due(),
                TIMER_MENU => watch_menu(hwnd),
                TIMER_FLYOUT => {
                    let _ = KillTimer(hwnd, TIMER_FLYOUT);
                    with_local(|l| {
                        for h in [&mut l.flyout_hook, &mut l.flyout_fg_hook] {
                            if !h.is_invalid() {
                                let _ = UnhookWinEvent(*h);
                                *h = HWINEVENTHOOK::default();
                            }
                        }
                    });
                    if let Some(s) = shared() {
                        if let Ok(mut f) = s.flyout.lock() {
                            *f = None;
                        }
                    }
                }
                TIMER_ANNOUNCE | TIMER_ANNOUNCE_AGAIN => {
                    let _ = KillTimer(hwnd, wparam.0);
                    raise_tray();
                    // Apps re-add their icons when they hear the taskbar was (re)created.
                    let created = RegisterWindowMessageW(w!("TaskbarCreated"));
                    if created != 0 {
                        let _ = SendNotifyMessageW(HWND_BROADCAST, created, WPARAM(0), LPARAM(0));
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SHELL_FLYOUT => {
            with_local(|l| {
                // Shown, or (a panel kept around) moved on screen or brought to the front.
                if l.flyout_hook.is_invalid() {
                    l.flyout_hook = SetWinEventHook(
                        EVENT_OBJECT_SHOW,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        None,
                        Some(flyout_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                }
                if l.flyout_fg_hook.is_invalid() {
                    l.flyout_fg_hook = SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        None,
                        Some(flyout_event_proc),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                }
            });
            let _ = SetTimer(hwnd, TIMER_FLYOUT, 2500, None);
            LRESULT(0)
        }
        WM_SHELL_MENU => {
            let _ = SetTimer(hwnd, TIMER_MENU, 120, None);
            LRESULT(0)
        }
        // What apps ask the taskbar itself: Explorer answers.
        m if m == WM_COMMAND || (WM_USER..0xC000).contains(&m) => {
            LRESULT(forward(msg, wparam, lparam).unwrap_or(0))
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn read_tray_data(cds: &CopyData) -> Option<(u32, Nid32)> {
    if cds.dw_data != 1 || cds.lp_data.is_null() || (cds.cb_data as usize) < 8 + 24 + 256 {
        return None;
    }
    let mut d: TrayData = unsafe { std::mem::zeroed() };
    let n = (cds.cb_data as usize).min(std::mem::size_of::<TrayData>());
    unsafe {
        std::ptr::copy_nonoverlapping(cds.lp_data, &mut d as *mut TrayData as *mut u8, n);
    }
    (d.signature == TRAY_SIGNATURE).then_some((d.message, d.nid))
}

fn wide_str(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).trim().to_string()
}

fn icon_key(nid: &Nid32) -> u64 {
    if nid.flags & NIF_GUID != 0 && nid.guid != GUID::zeroed() {
        let g = nid.guid.to_u128();
        ((g as u64) ^ ((g >> 64) as u64)) | (1 << 63)
    } else {
        ((nid.hwnd as u64) << 32) | nid.uid as u64
    }
}

/// Updates the icon list from one `Shell_NotifyIcon` call. Returns whether it applied.
/// `known_to_explorer`: Explorer accepted the message (or there is no Explorer taskbar).
fn apply_tray_message(m: u32, nid: &Nid32, known_to_explorer: bool) -> bool {
    let Some(sh) = shared() else { return false };
    let key = icon_key(nid);
    let png = if nid.flags & NIF_ICON != 0 && matches!(m, NIM_ADD | NIM_MODIFY) {
        let px = (TRAY_ICON_DIP * ui_dpi()).div_ceil(96);
        Some(icon_png_sharp(HICON(nid.hicon as usize as *mut _), px))
    } else {
        None
    };
    let Ok(mut icons) = sh.icons.lock() else {
        return false;
    };
    let pos = icons.iter().position(|i| i.key == key);
    let applied = match m {
        NIM_ADD | NIM_MODIFY => {
            let idx = match pos {
                Some(p) => p,
                // NIM_MODIFY for an icon added before this host existed (an app that does not
                // re-add its icons when the taskbar is re-created): Explorer has it, so show it.
                None if m == NIM_ADD || known_to_explorer => {
                    icons.push(Icon {
                        key,
                        hwnd: nid.hwnd,
                        uid: nid.uid,
                        callback: 0,
                        version: 0,
                        tip: String::new(),
                        hidden: false,
                        png: None,
                        icon_id: 0,
                        pid: pid_of(HWND(nid.hwnd as usize as *mut _)),
                    });
                    drop_fallback_for(pid_of(HWND(nid.hwnd as usize as *mut _)));
                    icons.len() - 1
                }
                None => return false,
            };
            let ic = &mut icons[idx];
            if nid.hwnd != 0 {
                ic.hwnd = nid.hwnd;
            }
            if nid.flags & NIF_MESSAGE != 0 {
                ic.callback = nid.callback;
            }
            if nid.flags & NIF_TIP != 0 {
                ic.tip = wide_str(&nid.tip);
            }
            if nid.flags & NIF_STATE != 0 && nid.state_mask & NIS_HIDDEN != 0 {
                ic.hidden = nid.state & NIS_HIDDEN != 0;
            }
            if let Some(p) = png {
                ic.png = p;
                ic.icon_id = sh.icon_seq.fetch_add(1, Ordering::Relaxed);
            }
            true
        }
        NIM_DELETE => {
            if let Some(p) = pos {
                icons.remove(p);
            }
            pos.is_some()
        }
        NIM_SETVERSION => {
            if let Some(p) = pos {
                icons[p].version = nid.version;
            }
            pos.is_some()
        }
        _ => pos.is_some(),
    };
    drop(icons);
    if applied && m != NIM_SETVERSION {
        sh.changed(CHANGED_TRAY);
    }
    applied
}

/// Icons of apps that exited without removing them.
fn prune_dead_icons() {
    let Some(sh) = shared() else { return };
    let removed = sh
        .icons
        .lock()
        .map(|mut v| {
            let n = v.len();
            v.retain(|i| unsafe { IsWindow(HWND(i.hwnd as usize as *mut _)).as_bool() });
            n != v.len()
        })
        .unwrap_or(false);
    if removed {
        sh.changed(CHANGED_TRAY);
    }
}

// ---------------------------------------------------------------- stand-in icons

/// A tray icon an app added before the app started and never sent again (it ignores
/// `TaskbarCreated`): shown from the picture Windows keeps of it, opening the app on a click.
struct Fallback {
    key: u64,
    exe: String,
    tip: String,
    png: Option<Arc<Vec<u8>>>,
    icon_id: u64,
    pids: Vec<u32>,
    snap_len: usize,
}

/// `ExecutablePath` in NotifyIconSettings starts with a known folder's id.
fn resolve_known_folder(path: &str) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let root = env("SystemRoot");
    let map: [(&str, String); 4] = [
        ("{6D809377-6AF0-444B-8957-A3773F02200E}", env("ProgramW6432")),
        ("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", env("ProgramFiles(x86)")),
        ("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", format!("{root}\\System32")),
        ("{F38BF404-1D43-42F2-9305-67DE0B28FC23}", root.clone()),
    ];
    for (id, dir) in map {
        if path.len() > id.len() && path[..id.len()].eq_ignore_ascii_case(id) && !dir.is_empty() {
            return format!("{dir}{}", &path[id.len()..]);
        }
    }
    path.to_string()
}

fn reg_value(key: HKEY, name: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let mut len = 0u32;
        RegQueryValueExW(key, name, None, None, None, Some(&mut len)).ok().ok()?;
        if len == 0 || len > 512 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        RegQueryValueExW(key, name, None, None, Some(buf.as_mut_ptr()), Some(&mut len)).ok().ok()?;
        buf.truncate(len as usize);
        Some(buf)
    }
}

fn reg_string(key: HKEY, name: PCWSTR) -> String {
    reg_value(key, name)
        .map(|b| {
            let w: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            wide_str(&w)
        })
        .unwrap_or_default()
}

/// The file's own description ("Riot Vanguard"), for an icon that saved no tooltip.
pub(crate) fn file_description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    unsafe {
        let p = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&p, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&p, 0, size, data.as_mut_ptr() as *mut _).ok()?;
        let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool()
            || len < 4
        {
            return None;
        }
        let lang = *(ptr as *const u16);
        let cp = *(ptr as *const u16).add(1);
        let q = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
        if !VerQueryValueW(data.as_ptr() as *const _, &q, &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let s = wide_str(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    }
}

/// The saved picture (a PNG) at the tray's size.
fn snapshot_png(snap: &[u8], px: u32) -> Option<Arc<Vec<u8>>> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, LR_DEFAULTCOLOR};
    unsafe {
        let h = CreateIconFromResourceEx(snap, true, 0x0003_0000, 0, 0, LR_DEFAULTCOLOR).ok()?;
        let png = icon_png_sharp(h, px);
        let _ = DestroyIcon(h);
        png
    }
}

/// Running apps that Windows' tray shows an icon for but that never sent it here.
fn refresh_fallback() {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let Some(sh) = shared() else { return };
    let mut pids = vec![0u32; 2048];
    let mut got = 0u32;
    if unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut got) }.is_err() {
        return;
    }
    pids.truncate(got as usize / 4);
    let mut running: HashMap<String, Vec<u32>> = HashMap::new();
    for &pid in &pids {
        if pid > 4 {
            if let Some(p) = process_path(pid) {
                running.entry(p.to_lowercase()).or_default().push(pid);
            }
        }
    }
    // Apps that sent their icons here, this app, and Explorer's own icons (the bar has those).
    let mut covered: std::collections::HashSet<String> = sh
        .icons
        .lock()
        .map(|v| v.iter().filter_map(|i| process_path(i.pid)).map(|p| p.to_lowercase()).collect())
        .unwrap_or_default();
    if let Some(me) = process_path(unsafe { GetCurrentProcessId() }) {
        covered.insert(me.to_lowercase());
    }
    let explorer = format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap_or_default()).to_lowercase();
    covered.insert(explorer);

    let old: Vec<Fallback> = sh.fallback.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let mut found: Vec<Fallback> = Vec::new();
    let px = (TRAY_ICON_DIP * ui_dpi()).div_ceil(96);
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Control Panel\\NotifyIconSettings"), 0, KEY_READ, &mut root).is_ok() {
            let mut i = 0u32;
            loop {
                let mut name = [0u16; 128];
                let mut len = name.len() as u32;
                if RegEnumKeyExW(root, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                    break;
                }
                i += 1;
                let mut sub = HKEY::default();
                if RegOpenKeyExW(root, PCWSTR(name.as_ptr()), 0, KEY_READ, &mut sub).is_err() {
                    continue;
                }
                let exe = resolve_known_folder(&reg_string(sub, w!("ExecutablePath")));
                let lower = exe.to_lowercase();
                let wanted = !exe.is_empty()
                    && !covered.contains(&lower)
                    && running.contains_key(&lower)
                    && !found.iter().any(|f| f.exe.eq_ignore_ascii_case(&exe));
                if wanted {
                    if let Some(snap) = reg_value(sub, w!("IconSnapshot")) {
                        let key = {
                            use std::hash::{Hash, Hasher};
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            lower.hash(&mut h);
                            (h.finish() & !(3 << 62)) | (1 << 62)
                        };
                        let pids = running.get(&lower).cloned().unwrap_or_default();
                        let reuse = old.iter().find(|f| f.key == key && f.snap_len == snap.len());
                        let f = match reuse {
                            Some(o) => Fallback {
                                key,
                                exe: exe.clone(),
                                tip: o.tip.clone(),
                                png: o.png.clone(),
                                icon_id: o.icon_id,
                                pids,
                                snap_len: o.snap_len,
                            },
                            None => {
                                let tip = Some(reg_string(sub, w!("InitialTooltip")))
                                    .filter(|t| !t.trim().is_empty())
                                    .or_else(|| file_description(&exe))
                                    .unwrap_or_else(|| file_stem(&exe).to_string());
                                Fallback {
                                    key,
                                    exe: exe.clone(),
                                    tip,
                                    png: snapshot_png(&snap, px),
                                    icon_id: sh.icon_seq.fetch_add(1, Ordering::Relaxed),
                                    pids,
                                    snap_len: snap.len(),
                                }
                            }
                        };
                        found.push(f);
                    }
                }
                let _ = RegCloseKey(sub);
            }
            let _ = RegCloseKey(root);
        }
    }
    for f in &found {
        if !old.iter().any(|o| o.key == f.key) {
            announce_to(&f.pids);
        }
    }
    let same = found.len() == old.len()
        && found.iter().zip(&old).all(|(a, b)| a.key == b.key && a.icon_id == b.icon_id);
    if let Ok(mut v) = sh.fallback.lock() {
        *v = found;
    }
    if !same {
        sh.changed(CHANGED_TRAY);
    }
}

/// While a tray menu opened from the popup is up: once the mouse is on another app's window
/// (not the popup, not the menu), the popup may close.
unsafe fn watch_menu(tray: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};
    let Some(sh) = shared() else { return };
    let Some((pid, at)) = sh.menu.lock().ok().and_then(|m| *m) else {
        let _ = KillTimer(tray, TIMER_MENU);
        return;
    };
    if at.elapsed() < Duration::from_millis(300) {
        return;
    }
    let mut pt = Default::default();
    if GetCursorPos(&mut pt).is_err() {
        return;
    }
    let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
    let over = pid_of(root);
    if (over == pid || over == GetCurrentProcessId()) && at.elapsed() < Duration::from_secs(120) {
        return;
    }
    if let Ok(mut m) = sh.menu.lock() {
        *m = None;
    }
    let _ = KillTimer(tray, TIMER_MENU);
    sh.changed(CHANGED_MENU_DONE);
}

unsafe extern "system" fn flyout_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let wanted = matches!(event, EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_SHOW | EVENT_OBJECT_LOCATIONCHANGE);
    if wanted && !hwnd.is_invalid() && id_object == 0 && id_child == 0 {
        flyout_shown(hwnd);
    }
}

/// Apps such as PowerToys open their tray panel at the taskbar's corner, wherever the click was
/// (they don't ask where the icon is). One that shows there just after a click in the popup is
/// moved under the click, as it would sit over Windows' own tray (again if it slides back, for
/// as long as the watch lasts).
unsafe fn flyout_shown(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let Some(sh) = shared() else { return };
    let Some(anchor) = sh.flyout.lock().ok().and_then(|f| *f) else {
        return;
    };
    if GetAncestor(hwnd, GA_ROOT) != hwnd || !IsWindowVisible(hwnd).as_bool() {
        return;
    }
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return;
    }
    let pt = windows::Win32::Foundation::POINT { x: anchor.0, y: anchor.1 };
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return;
    }
    let (m, wk) = (mi.rcMonitor, mi.rcWork);
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    let corner = rc.right >= m.right - 96 && rc.bottom >= m.bottom - 220;
    let panel = w > 40 && h > 40 && w < (m.right - m.left) / 2 && h < (m.bottom - m.top) * 4 / 5;
    if !corner || !panel || is_dock_window(hwnd) {
        return;
    }
    let x = (anchor.0 - w / 2).clamp(m.left + 8, (m.right - w - 8).max(m.left));
    let y = wk.top + 8;
    let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER);
}

/// `TaskbarCreated` to one app's windows: an app that missed the earlier announcements (it
/// started while this app was not running) adds its icon here again, if it listens.
fn announce_to(pids: &[u32]) {
    struct Ctx<'a> {
        pids: &'a [u32],
        msg: u32,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let c = &*(lp.0 as *const Ctx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if c.pids.contains(&pid) {
            let _ = SendNotifyMessageW(hwnd, c.msg, WPARAM(0), LPARAM(0));
        }
        true.into()
    }
    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        if msg != 0 {
            let c = Ctx { pids, msg };
            let _ = EnumWindows(Some(each), LPARAM(&c as *const Ctx as isize));
        }
    }
}

/// An app sent its own icon: its stand-in goes.
fn drop_fallback_for(pid: u32) {
    let Some(sh) = shared() else { return };
    let removed = sh
        .fallback
        .lock()
        .map(|mut v| {
            let n = v.len();
            v.retain(|f| !f.pids.contains(&pid));
            n != v.len()
        })
        .unwrap_or(false);
    if removed {
        sh.changed(CHANGED_TRAY);
    }
}

/// A click on a stand-in: bring the app's main window up (it may be hidden in the tray).
fn open_fallback_app(pids: &[u32], exe: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, IsIconic, SetForegroundWindow, ShowWindow, GW_OWNER, SW_RESTORE, SW_SHOW,
    };
    struct Find<'a> {
        pids: &'a [u32],
        best: Option<(HWND, bool)>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !f.pids.contains(&pid) {
            return true.into();
        }
        let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut title = [0u16; 8];
        let has_title = GetWindowTextW(hwnd, &mut title) > 0;
        if owner.is_invalid() && has_title && ex & WS_EX_TOOLWINDOW.0 == 0 {
            let visible = IsWindowVisible(hwnd).as_bool();
            if f.best.is_none_or(|(_, v)| visible && !v) {
                f.best = Some((hwnd, visible));
            }
        }
        true.into()
    }
    let mut f = Find { pids, best: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Find as isize));
        if let Some((h, visible)) = f.best {
            for &p in pids {
                let _ = AllowSetForegroundWindow(p);
            }
            let _ = ShowWindow(h, if !visible { SW_SHOW } else if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(h);
        } else {
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            let _ = ShellExecuteW(None, w!("open"), &HSTRING::from(exe), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
    }
}

// ---------------------------------------------------------------- Zalo popups

/// Finds Zalo's main window and watches that process for new windows (its message popups).
fn zalo_refresh() {
    let alive = with_local(|l| {
        !l.zalo_proc.is_invalid() && unsafe { WaitForSingleObject(l.zalo_proc, 0) } != WAIT_OBJECT_0
    })
    .unwrap_or(false);
    if alive {
        return;
    }
    struct Find {
        hwnd: HWND,
        pid: u32,
        exe: String,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        // Its message popup has the same title and class, but is always on top.
        let topmost = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if !topmost && title_of(h) == "Zalo" && class_of(h) == "Chrome_WidgetWin_1" {
            let pid = pid_of(h);
            if let Some(path) = process_path(pid) {
                if file_stem(&path).eq_ignore_ascii_case("Zalo") {
                    f.hwnd = h;
                    f.pid = pid;
                    f.exe = path;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }
    let mut f = Find {
        hwnd: HWND::default(),
        pid: 0,
        exe: String::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut Find as isize));
    }
    with_local(|l| unsafe {
        if !l.zalo_hook.is_invalid() {
            let _ = UnhookWinEvent(l.zalo_hook);
            l.zalo_hook = HWINEVENTHOOK::default();
        }
        if !l.zalo_proc.is_invalid() {
            let _ = CloseHandle(l.zalo_proc);
            l.zalo_proc = HANDLE::default();
        }
        if f.pid == 0 {
            return;
        }
        l.zalo_main = f.hwnd;
        l.zalo_exe = f.exe;
        l.zalo_proc = OpenProcess(PROCESS_SYNCHRONIZE, false, f.pid).unwrap_or_default();
        l.zalo_hook = SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(event_proc),
            f.pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    });
}

/// A Zalo window came up: if it is a message popup, it goes out of sight before Windows draws
/// it, and is read in a moment.
pub fn zalo_window_shown(hwnd: HWND) {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || class_of(hwnd) != "Chrome_WidgetWin_1"
            || with_local(|l| l.zalo_main == hwnd).unwrap_or(false)
            || !popup_veil::looks_like_message(hwnd)
        {
            return;
        }
    }
    if popup_veil::is_on() {
        popup_veil::hide(hwnd);
    }
    let tray = with_local(|l| {
        l.zalo_pending.retain(|p| p.hwnd != hwnd);
        let shown = Instant::now();
        l.zalo_pending.push(ZaloPopup { hwnd, due: shown + Duration::from_millis(120), tries: 0, shown });
        l.tray
    })
    .unwrap_or_default();
    if !tray.is_invalid() {
        unsafe {
            let _ = SetTimer(tray, TIMER_ZALO, 150, None);
        }
    }
}

/// The state `zalo_read_due` works on, for a test's own thread.
#[cfg(test)]
pub fn start_reading_here() {
    LOCAL.with(|l| *l.borrow_mut() = Some(Local::new(HWND::default(), 16)));
}

pub fn zalo_read_due() {
    let now = Instant::now();
    let (due, tray, left) = with_local(|l| {
        let (due, keep): (ZaloPending, ZaloPending) =
            l.zalo_pending.drain(..).partition(|p| p.due <= now);
        l.zalo_pending = keep;
        (due, l.tray, !l.zalo_pending.is_empty())
    })
    .unwrap_or_default();
    let again = |hwnd, ms, tries, shown| {
        let due = Instant::now() + Duration::from_millis(ms);
        with_local(|l| l.zalo_pending.push(ZaloPopup { hwnd, due, tries, shown }));
    };
    for ZaloPopup { hwnd, tries, shown, .. } in due {
        if unsafe { !IsWindow(hwnd).as_bool() } {
            continue;
        }
        let watching = tries == ZALO_WATCH;
        if watching && unsafe { !IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let asked = Instant::now();
        let answers = popup_veil::answers(hwnd);
        let (texts, call) = if answers { popup_texts(hwnd) } else { Default::default() };
        let too_long = shown.elapsed() >= ZALO_UNREAD;
        if texts.is_empty() && (!answers || asked.elapsed() >= ZALO_BUSY) && (watching || !too_long) {
            // Its tries count from when it answers again.
            again(hwnd, 300, if watching { ZALO_WATCH } else { 0 }, shown);
            continue;
        }
        if call {
            popup_veil::give_back(hwnd);
            continue;
        }
        let sig = texts_sig(&texts);
        let same = with_local(|l| l.zalo_seen.get(&(hwnd.0 as isize)) == Some(&sig)).unwrap_or(false);
        // Just shown, it can still report the last message for a moment; the same text after the
        // last try is the same message sent again.
        if !watching && (texts.is_empty() || same) && tries < 4 && !too_long {
            again(hwnd, 200, tries + 1, shown);
            continue;
        }
        if texts.is_empty() {
            if !watching {
                // Nothing to show in its place.
                popup_veil::give_back(hwnd);
            }
        } else {
            if popup_veil::is_on() {
                popup_veil::hide(hwnd);
            }
            if !(watching && same) {
                zalo_banner(hwnd, &texts, sig);
            }
        }
        // Messages that come while the popup is up only change its text: look again until it goes.
        if unsafe { IsWindowVisible(hwnd).as_bool() } {
            again(hwnd, 700, ZALO_WATCH, shown);
        }
    }
    let more = left || with_local(|l| !l.zalo_pending.is_empty()).unwrap_or(false);
    if !more && !tray.is_invalid() {
        unsafe {
            let _ = KillTimer(tray, TIMER_ZALO);
        }
    }
}

/// The text lines a popup shows (through UI Automation, which Chromium answers), and whether it
/// is about a call.
fn popup_texts(hwnd: HWND) -> (Vec<String>, bool) {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_TextControlTypeId,
    };
    let (mut out, mut controls): (Vec<String>, Vec<String>) = Default::default();
    unsafe {
        let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else {
            return (out, false);
        };
        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return (out, false);
        };
        let Ok(cond) = uia.CreateTrueCondition() else {
            return (out, false);
        };
        let Ok(all) = root.FindAll(TreeScope_Descendants, &cond) else {
            return (out, false);
        };
        let n = all.Length().unwrap_or(0).min(80);
        for i in 0..n {
            let Ok(el) = all.GetElement(i) else { continue };
            let Ok(name) = el.CurrentName() else { continue };
            if el.CurrentControlType().ok() != Some(UIA_TextControlTypeId) {
                controls.push(name.to_string());
                continue;
            }
            let t = name.to_string().trim().to_string();
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out.retain(|t| !t.eq_ignore_ascii_case("zalo"));
    (out, popup_veil::is_call(&controls))
}

fn texts_sig(texts: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    texts.hash(&mut h);
    h.finish()
}

fn zalo_banner(hwnd: HWND, texts: &[String], sig: u64) {
    let Some((main, exe, seq)) = with_local(|l| {
        if l.zalo_seen.len() > 64 {
            l.zalo_seen.clear();
        }
        l.zalo_seen.insert(hwnd.0 as isize, sig);
        l.zalo_seq += 1;
        (l.zalo_main, l.zalo_exe.clone(), l.zalo_seq)
    }) else {
        return;
    };
    let dpi = ui_dpi();
    let px = ((50 * dpi).div_ceil(96) as i32).clamp(32, 256);
    let title: String = texts[0].chars().take(160).collect();
    let banner = NotifBanner {
        id: (1u64 << 48) | seq,
        app_name: "Zalo".to_string(),
        title,
        // Only who wrote, not what: the app fills in "New message" in its own language.
        body: String::new(),
        accent_hex: "#0068FF",
        badge_text: "Z",
        target_hwnd: main.0 as isize,
        app_match_hint: "Zalo".to_string(),
        unread_count: 0,
        icon_png: (!exe.is_empty())
            .then(|| crate::notifications::file_icon_png(&exe, px))
            .flatten(),
        toast_id: 0,
        popup_hwnd: hwnd.0 as isize,
    };
    if let Some(sh) = shared() {
        if let Ok(mut z) = sh.zalo.lock() {
            *z = Some(banner);
        }
        sh.changed(CHANGED_ZALO);
    }
}

#[cfg(test)]
mod tray_order_tests {
    use super::*;

    const OURS: u8 = 1;
    const DOCK: u8 = 2;
    const EXPLORER: u8 = 3;

    #[test]
    fn climbs_past_explorer_but_not_past_another_host() {
        assert!(must_climb(&[EXPLORER, OURS], OURS, EXPLORER));
        assert!(must_climb(&[DOCK, EXPLORER, OURS], OURS, EXPLORER));
        assert!(must_climb(&[EXPLORER, DOCK, OURS], OURS, EXPLORER));
        assert!(!must_climb(&[OURS, EXPLORER], OURS, EXPLORER));
        assert!(!must_climb(&[OURS, DOCK, EXPLORER], OURS, EXPLORER));
        assert!(!must_climb(&[DOCK, OURS, EXPLORER], OURS, EXPLORER));
    }

    #[test]
    fn hands_down_and_never_back_up() {
        let down = |windows: &[u8]| next_down(windows, OURS, Some(EXPLORER));
        assert_eq!(down(&[OURS, EXPLORER]), Some(EXPLORER));
        assert_eq!(down(&[OURS, DOCK, EXPLORER]), Some(DOCK));
        assert_eq!(down(&[DOCK, OURS, EXPLORER]), Some(EXPLORER));
        // Lowered under the taskbar while the app asks it something itself.
        assert_eq!(down(&[DOCK, EXPLORER, OURS]), Some(EXPLORER));
        assert_eq!(next_down(&[DOCK, OURS], OURS, None), None);
    }

    #[test]
    fn two_hosts_that_both_climb_come_to_rest() {
        // The other one always wants to be first, as the dock does; the taskbar begins on top.
        let mut windows = vec![EXPLORER, OURS, DOCK];
        let to_top = |windows: &mut Vec<u8>, who| {
            windows.retain(|h| *h != who);
            windows.insert(0, who);
        };
        let mut moves = 0;
        for _ in 0..20 {
            if must_climb(&windows, OURS, EXPLORER) {
                to_top(&mut windows, OURS);
                moves += 1;
            }
            if windows[0] != DOCK {
                to_top(&mut windows, DOCK);
                moves += 1;
            }
        }
        assert_eq!((windows, moves), (vec![DOCK, OURS, EXPLORER], 2));
    }
}

#[cfg(test)]
mod dock_window_tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP,
    };

    unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    /// A hidden window of the class (registered first unless it is one of Windows' own).
    fn window(class: PCWSTR, register: bool) -> HWND {
        unsafe {
            if register {
                let wc = WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: class, ..Default::default() };
                assert_ne!(RegisterClassW(&wc), 0);
            }
            CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap()
        }
    }

    #[test]
    fn knows_the_docks_windows_by_class_and_by_process() {
        let helper = window(w!("Static"), false);
        let lookalike = window(w!("MyTaskbarDock"), true);
        assert!(!is_dock_window(HWND::default()));
        assert!(!is_dock_window(helper));
        assert!(!is_dock_window(lookalike));

        let glass = window(w!("TaskbarDockGlass.Test"), true);
        assert!(is_dock_window(glass), "by its class");
        assert!(!is_dock_window(helper), "only the host marks the process");

        let host = window(w!("TaskbarDockHost.Test"), true);
        assert!(is_dock_window(helper), "by the host's process");
        unsafe {
            for h in [helper, lookalike, glass, host] {
                let _ = DestroyWindow(h);
            }
        }
    }
}
