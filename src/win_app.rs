use crate::{audio, config, i18n, lyrics, media, notifications, perf, system, tray};
use crate::audio::{AudioDevice, AudioSpectrum, VolumeState};
use crate::config::AppConfig;
use crate::lyrics::LyricsController;
use crate::media::{MediaCommand, MediaController};
use crate::notifications::{window_exe_name, NotifWake, NotificationController};
use crate::perf::{HighResTimer, PerfState};
use crate::renderer::{BarSpec, NativeRenderer};
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use crate::system::SystemController;
use crate::textedit::EditKey;
use crate::topbar;
use crate::tray::{TrayIcon, CMD_OPEN_STUDIO, CMD_QUIT, CMD_TOGGLE_VISIBLE};
use crate::ui::{
    RectF, SystemHudKind, UiEffect, UiState, BAR_SIZE_MAX, BAR_SIZE_MIN, CANVAS_H, CANVAS_W,
};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT,
    RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXCLUDED_FROM_PEEK,
    DWMWA_USE_HOSTBACKDROPBRUSH,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcessId, CreateMutexW, INFINITE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::{
    RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL,
    VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_NUMLOCK, VK_RIGHT, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, IsWindowVisible,
    KillTimer, LoadCursorW, LoadIconW, MsgWaitForMultipleObjectsEx,
    PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, SetWindowDisplayAffinity, SetWindowLongW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, EVENT_SYSTEM_FOREGROUND,
    GWL_EXSTYLE, HWND_TOPMOST, IDC_ARROW,
    MSG, MWMO_INPUTAVAILABLE, PBT_APMPOWERSTATUSCHANGE, PBT_POWERSETTINGCHANGE, PM_REMOVE, QS_ALLINPUT, SM_CXSCREEN,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSENDCHANGING,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SET_WINDOW_POS_FLAGS, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_COMMAND,
    WM_DESTROY, WM_DEVICECHANGE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES, WM_INPUT, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_APP_MEDIA: u32 = WM_APP + 1;
const WM_APP_VOLUME: u32 = WM_APP + 2;
const WM_APP_STATS: u32 = WM_APP + 3;
const WM_APP_TRAY: u32 = WM_APP + 5;
const WM_APP_AUDIO_DEVICES: u32 = WM_APP + 6;
const WM_APP_NOTIFICATION: u32 = WM_APP + 7;
const WM_APP_LYRICS: u32 = WM_APP + 8;
const WM_APP_REVEAL: u32 = WM_APP + 9;
const WM_APP_TRAY_MENU: u32 = WM_APP + 10;
const WM_APP_FOREGROUND_CHECK: u32 = WM_APP + 11;
const WM_APP_WIDGETS: u32 = WM_APP + 12;
const WM_APP_SHELL: u32 = WM_APP + 13;
const WM_APP_MEDIA_ICON: u32 = WM_APP + 14;
const WM_APP_AUDIO_READ: u32 = WM_APP + 15;
const WM_APP_UPDATE: u32 = WM_APP + 16;

pub const CLASS_NAME: PCWSTR = w!("GlassTopBar");
/// What it was up to 1.3.7, and still is in Rustamic, the app this one is based on.
const OLD_CLASS_NAME: PCWSTR = w!("DynamicRustNativeIsland");
/// Answer to `UiEffect::RefreshAudio`, on its way to the UI.
static AUDIO_READ: std::sync::Mutex<Option<audio::AudioRead>> = std::sync::Mutex::new(None);
/// Icon fetched for a playing app, on its way to the UI: what it was looked up for, its PNG.
type FetchedIcon = ((String, i32), Option<std::sync::Arc<Vec<u8>>>);
static MEDIA_ICON_READY: std::sync::Mutex<Option<FetchedIcon>> = std::sync::Mutex::new(None);
const WM_CONTEXTMENU: u32 = 0x007B;

/// The name Rustamic and the versions up to 1.3.7 use: of all of them only one can run.
const SINGLE_INSTANCE_MUTEX_NAME: PCWSTR = w!("Local\\Rustamic_DynamicRust_SingleInstance_v1");

/// Process-wide named mutex guard ensuring strictly ONE instance runs at a time.
struct SingleInstanceGuard(HANDLE);

impl SingleInstanceGuard {
    fn acquire_named(mutex_name: PCWSTR) -> Option<Self> {
        unsafe {
            let handle = CreateMutexW(None, false, mutex_name).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE::default();
        }
    }
}

/// Closes any leftover pre-mutex Rustamic windows from older versions (which share the same
/// window class and exit cleanly on `WM_COMMAND(CMD_QUIT)`), preventing duplicate Islands on upgrade.
fn close_legacy_duplicate_windows(class_name: PCWSTR) {
    let mut found_any = false;
    let mut prev = HWND::default();
    for _ in 0..16 {
        let next = unsafe {
            FindWindowExW(
                HWND::default(),
                prev,
                class_name,
                PCWSTR::null(),
            )
        };
        let Ok(h) = next else {
            break;
        };
        if h.is_invalid() || h == prev {
            break;
        }
        found_any = true;
        unsafe {
            let _ = PostMessageW(h, WM_COMMAND, WPARAM(CMD_QUIT as usize), LPARAM(0));
        }
        prev = h;
    }
    if found_any {
        std::thread::sleep(std::time::Duration::from_millis(180));
    }
}

fn extend_dwm_glass_frame(hwnd: HWND) {
    unsafe {
        let use_host_backdrop = BOOL(1);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            &use_host_backdrop as *const _ as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
        // Stays in sight while Windows peeks at one window and hides the others.
        let excluded = BOOL(1);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &excluded as *const _ as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

const TIMER_CLOCK_ID: usize = 1;
const TIMER_STUDIO_HW_ID: usize = 2;
const TIMER_STARTUP_TRIM_ID: usize = 4;
const TIMER_FULLSCREEN_ID: usize = 5;
const TIMER_FALLBACK_HIT_ID: usize = 6;
const TIMER_RAM_TRIM_ID: usize = 7;
const TIMER_BRIGHTNESS_ID: usize = 9;
/// One-shot: re-read the keyboard layout after asking the window in front to switch.
const TIMER_KBD_ID: usize = 10;
/// After Explorer (re)started: checks once a second that the bar's strip is kept free.
const TIMER_APPBAR_ID: usize = 11;
/// `HSHELL_LANGUAGE` from the shell hook: the keyboard language changed / a layout was added.
const HSHELL_LANGUAGE: usize = 8;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;

/// Programs whose always-on-top windows stay above the bar: screen capture and measuring tools,
/// Kaspersky's alerts, the Magnifier, the On-Screen Keyboard and Task Manager.
const ABOVE_BAR: [&str; 11] = [
    "snippingtool.exe",
    "screenclippinghost.exe",
    "powertoys.powerocr.exe",
    "powertoys.colorpickerui.exe",
    "powertoys.measuretoolui.exe",
    "powertoys.zoomit.exe",
    "avpui.exe",
    "ksdeui.exe",
    "magnify.exe",
    "osk.exe",
    "taskmgr.exe",
];
/// Those whose ordinary window covers the bar as well while it is in front.
const ABOVE_BAR_IN_FRONT: [&str; 2] = ["avpui.exe", "ksdeui.exe"];

/// The window the bar goes right below, or `HWND_TOPMOST` to go above every other one. `topmost`:
/// the visible always-on-top windows of other programs, the topmost first. `overlays`: how many of
/// them from the top are click-through overlays, such as a drawn cursor. `front`: the window in
/// front when it is an ordinary one.
fn seat(topmost: &[(HWND, String)], overlays: usize, front: Option<&(HWND, String)>) -> HWND {
    if let Some((h, _)) = front.filter(|(_, exe)| ABOVE_BAR_IN_FRONT.contains(&exe.as_str())) {
        return *h;
    }
    let listed = topmost.iter().rposition(|(_, exe)| ABOVE_BAR.contains(&exe.as_str()));
    listed.max(overlays.checked_sub(1)).map_or(HWND_TOPMOST, |i| topmost[i].0)
}

fn is_topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

/// The window in front, unless it is an always-on-top one.
fn ordinary_front() -> Option<(HWND, String)> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() || is_topmost(h) {
        return None;
    }
    Some((h, window_exe_name(h)?))
}

/// `seat` for the windows on the screen now.
fn seat_now() -> HWND {
    #[derive(Default)]
    struct Found {
        topmost: Vec<(HWND, String)>,
        overlays: usize,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        if !is_topmost(h) {
            // The always-on-top windows come first.
            return BOOL(0);
        }
        let mut cloaked = 0i32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut i32 as *mut _, 4);
        if IsWindowVisible(h).as_bool() && cloaked == 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            // The dock at the other edge doesn't count, nor does the bar itself.
            if pid == GetCurrentProcessId() || crate::shell_win::class_starts_with(h, "TaskbarDock") {
                return BOOL(1);
            }
            let f = &mut *(lp.0 as *mut Found);
            let click_through = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
            if f.overlays == f.topmost.len()
                && GetWindowLongW(h, GWL_EXSTYLE) as u32 & click_through == click_through
            {
                f.overlays += 1;
            }
            f.topmost.push((h, window_exe_name(h).unwrap_or_default()));
        }
        BOOL(1)
    }
    let mut found = Found::default();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut Found as isize));
    }
    seat(&found.topmost, found.overlays, ordinary_front().as_ref())
}

/// Puts the window above every other one but those `seat` leaves on top, without activating it.
fn raise_topmost(hwnd: HWND) {
    raise_with(hwnd, SET_WINDOW_POS_FLAGS(0));
}

/// Shows the hidden window at its place. `ShowWindow` would put it above every other one.
fn show_bar(hwnd: HWND) {
    raise_with(hwnd, SWP_SHOWWINDOW);
}

fn raise_with(hwnd: HWND, more: SET_WINDOW_POS_FLAGS) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_NOOWNERZORDER | more;
    place_below(hwnd, seat_now(), RECT::default(), flags);
}

/// Moves, sizes or shows the window right below `seat`. Windows refuses, and does none of it, when
/// that window has just closed or belongs to a program run as administrator: goes above the others then.
fn place_below(hwnd: HWND, seat: HWND, r: RECT, flags: SET_WINDOW_POS_FLAGS) {
    let place =
        |after| unsafe { SetWindowPos(hwnd, after, r.left, r.top, r.right - r.left, r.bottom - r.top, flags) };
    let _ = place(seat).or_else(|_| place(HWND_TOPMOST));
}

/// Another window came to the front: goes below it when it covers the bar, and back up after one
/// that did.
fn keep_seat(hwnd: HWND) {
    let covered = ordinary_front().is_some_and(|(_, exe)| ABOVE_BAR_IN_FRONT.contains(&exe.as_str()));
    if covered || !is_topmost(hwnd) {
        raise_topmost(hwnd);
    }
}

struct AppContext {
    hwnd: HWND,
    dpi: f32,
    /// The window's full rect (it may be cut down to the Top Bar strip: `fit_window_height`).
    win_rect: RECT,
    /// The pointer is on or just below the Top Bar (the window is kept at full height).
    cursor_near_bar: bool,
    /// Since when the window could be cut down to the Top Bar strip.
    bar_only_since: Option<Instant>,
    ui: UiState,
    perf: PerfState,
    media_ctrl: MediaController,
    lyrics_ctrl: LyricsController,
    notif_ctrl: NotificationController,
    sys_ctrl: SystemController,
    widgets_ctrl: crate::widgets_win::WidgetsController,
    updater: crate::update::Updater,
    shell_ctrl: crate::shell_win::ShellCtrl,
    volume_latest: Arc<Mutex<VolumeState>>,
    audio_devices_latest: Arc<Mutex<Vec<AudioDevice>>>,
    spectrum: AudioSpectrum,
    caps_lock_on: bool,
    num_lock_on: bool,
    ctrl_held: bool,
    /// The cursor is over an empty part of the Top Bar (no pill, island or popup).
    on_bare_bar: bool,
    has_laptop_lcd: bool,
    last_brightness: Option<u8>,
    brightness_timer_on: bool,
    last_device_hud_at: Instant,
    prev_bt_names: Vec<String>,
    pending_drag_out_path: Option<String>,
    /// The left button went down on the Island itself (not on one of its buttons).
    pill_pressed: bool,
    last_capsule_click: Option<(Instant, POINT, bool)>,
    click_through: bool,
    cursor_in_halo: bool,
    /// Cursor is over the Island capsule itself (not the Top Bar notification chip).
    island_hover: bool,
    last_cursor_pt: Option<(i32, i32)>,
    last_hit_check: Instant,
    /// A pointer move came too soon after the last hit-test: look again at this time, or the
    /// place where the pointer stopped would go unnoticed until the watchdog timer.
    hit_check_at: Option<Instant>,
    last_raw_input_at: Instant,
    hover_guard_ms: u32,
    studio_timer_on: bool,
    wm_taskbar_created: u32,
    /// Shell hook message (`HSHELL_*` notifications), 0 when the hook isn't registered.
    wm_shellhook: u32,
    /// Checks left for `TIMER_APPBAR_ID`.
    appbar_checks: u8,
    fullscreen_timer_on: bool,
    clock_timer_on: bool,
    /// Clock timer ticks every second (Top Bar time pill shows seconds) instead of every minute.
    clock_timer_fast: bool,
    pending_gpu_trim: bool,
    pending_manual_trim: bool,
    idle_trimmed: bool,
    raw_mouse_registered: bool,
    last_tray_menu_at: Instant,
    pending_tray_pt: Option<POINT>,
    tray: TrayIcon,
    visible: bool,
    hidden_by_fullscreen: bool,
}

thread_local! {
    static APP_CTX: RefCell<Option<AppContext>> = const { RefCell::new(None) };
}

/// Re-entrancy-safe `APP_CTX` accessor: uses `try_borrow_mut()` so nested Win32 callbacks
/// (e.g. `EVENT_SYSTEM_FOREGROUND`, `WM_INPUT`, `WM_TIMER` firing inside modal loops) can
/// NEVER panic/abort with `RefCell::BorrowMutError`.
fn with_ctx<R>(f: impl FnOnce(&mut AppContext) -> R) -> Option<R> {
    APP_CTX.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            guard.as_mut().map(f)
        } else {
            None
        }
    })
}

fn get_monitor_info_from_handle(hmon: HMONITOR, fallback_dpi: f32) -> (RECT, f32) {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut dpi = if fallback_dpi >= 72.0 {
            fallback_dpi
        } else {
            96.0
        };
        let mut dpi_x: u32 = 0;
        let mut dpi_y: u32 = 0;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x >= 72
        {
            dpi = dpi_x as f32;
        }
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let w = info.rcMonitor.right - info.rcMonitor.left;
            let h = info.rcMonitor.bottom - info.rcMonitor.top;
            if w > 0 && h > 0 {
                return (info.rcMonitor, dpi);
            }
        }
        let w = GetSystemMetrics(SM_CXSCREEN).max(1280);
        let mon = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: 1080,
        };
        (mon, dpi)
    }
}

fn get_primary_monitor_info(fallback_dpi: f32) -> (RECT, f32) {
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    get_monitor_info_from_handle(hmon, fallback_dpi)
}

fn refresh_monitor_hz(ctx: &mut AppContext) {
    let hmon = unsafe { MonitorFromWindow(ctx.hwnd, MONITOR_DEFAULTTONEAREST) };
    let (mon, dpi) = get_monitor_info_from_handle(hmon, ctx.dpi);
    let info = (mon.right - mon.left, mon.bottom - mon.top, (dpi / 96.0 * 100.0).round() as u32);
    if info != ctx.ui.display_info {
        ctx.ui.display_info = info;
        ctx.ui.dirty = true;
    }
    let hz = perf::detect_monitor_refresh_hz_for_window(ctx.hwnd);
    if hz != ctx.perf.detected_refresh_hz {
        ctx.perf.detected_refresh_hz = hz;
        ctx.perf.update_from_config(&ctx.ui.config);
        ctx.ui.hardware = ctx.perf.profile(&ctx.ui.config);
    }
}

/// Computes exact milliseconds until the next local minute boundary (:00) so the clock timer
/// wakes ONCE per minute instead of polling every 15s!
fn ms_until_next_minute() -> u32 {
    unsafe {
        let st = GetLocalTime();
        let rem_sec = 59u32.saturating_sub(st.wSecond as u32);
        let rem_ms = 1000u32.saturating_sub(st.wMilliseconds as u32);
        (rem_sec * 1000 + rem_ms + 60).clamp(500, 61_000)
    }
}

/// Top Bar time pill: wake right after the next second boundary.
fn ms_until_next_second() -> u32 {
    unsafe {
        let st = GetLocalTime();
        (1000u32.saturating_sub(st.wMilliseconds as u32) + 15).clamp(50, 1_100)
    }
}

fn clock_tick_ms(fast: bool) -> u32 {
    if fast {
        ms_until_next_second()
    } else {
        ms_until_next_minute()
    }
}

fn sync_timers(ctx: &mut AppContext) {
    let on_screen = ctx.visible && !ctx.hidden_by_fullscreen;
    if ctx.ui.on_screen != on_screen {
        ctx.ui.set_on_screen(on_screen);
    }
    crate::popup_veil::set_on(on_screen && ctx.ui.config.show_notifications);
    let want_sys = ctx.ui.wants_live_sys_stats();
    let prev_sys = ctx.sys_ctrl.active_flag.swap(want_sys, Ordering::Relaxed);
    if want_sys && !prev_sys {
        ctx.ui.hardware.app_ram_mb = perf::read_app_ram_mb();
        ctx.sys_ctrl.trigger_refresh();
    }
    unsafe {
        // 1. Minute-aligned clock timer (only active when show_clock is enabled!)
        // (Top Bar: also for the date pill; every second when the time pill shows seconds.)
        let fast =
            ctx.ui.bar_mode && ctx.ui.config.show_clock && ctx.ui.config.clock_seconds;
        if ctx.ui.config.show_clock || ctx.ui.bar_mode {
            if !ctx.clock_timer_on || ctx.clock_timer_fast != fast {
                let _ = SetTimer(ctx.hwnd, TIMER_CLOCK_ID, clock_tick_ms(fast), None);
                ctx.clock_timer_on = true;
                ctx.clock_timer_fast = fast;
            }
        } else if ctx.clock_timer_on {
            let _ = KillTimer(ctx.hwnd, TIMER_CLOCK_ID);
            ctx.clock_timer_on = false;
        }

        // 2. Studio HW stats timer (ONLY armed while Settings Studio is open!)
        let want_studio = ctx.ui.show_studio();
        if want_studio && !ctx.studio_timer_on {
            let _ = SetTimer(ctx.hwnd, TIMER_STUDIO_HW_ID, 2_000, None);
            ctx.studio_timer_on = true;
        } else if !want_studio && ctx.studio_timer_on {
            let _ = KillTimer(ctx.hwnd, TIMER_STUDIO_HW_ID);
            ctx.studio_timer_on = false;
        }

        // 3. Fullscreen safety fallback timer (EVENT_SYSTEM_FOREGROUND handles app switch in <1ms;
        // sparse 2.5s check catches in-window fullscreen toggles like YouTube 'F' key)
        let want_fs = ctx.ui.config.fullscreen_auto_hide && ctx.visible;
        if want_fs && !ctx.fullscreen_timer_on {
            let _ = SetTimer(ctx.hwnd, TIMER_FULLSCREEN_ID, 2_500, None);
            ctx.fullscreen_timer_on = true;
        } else if !want_fs && ctx.fullscreen_timer_on {
            let _ = KillTimer(ctx.hwnd, TIMER_FULLSCREEN_ID);
            ctx.fullscreen_timer_on = false;
        }

        // 4. Hybrid in-game / elevated-app hover watchdog (handles games & Admin windows that block
        // WM_INPUT via UIPI or exclusive Raw Input â€” 120ms when idle -> 0.00% CPU, 16ms when active!)
        let want_guard_ms = if on_screen {
            if ctx.hover_guard_ms == 16 { 16 } else { 120 }
        } else {
            0
        };
        if want_guard_ms == 0 {
            if ctx.hover_guard_ms != 0 {
                let _ = KillTimer(ctx.hwnd, TIMER_FALLBACK_HIT_ID);
                ctx.hover_guard_ms = 0;
            }
        } else if ctx.hover_guard_ms != want_guard_ms {
            let _ = SetTimer(ctx.hwnd, TIMER_FALLBACK_HIT_ID, want_guard_ms, None);
            ctx.hover_guard_ms = want_guard_ms;
        }

        // 4b. Unregister global mouse Raw Input when hidden/fullscreen so 1000-4000Hz gaming mice
        // never wake our UI thread while the Island is hidden!
        let want_raw_mouse = on_screen;
        if want_raw_mouse != ctx.raw_mouse_registered {
            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: if want_raw_mouse {
                    RIDEV_INPUTSINK
                } else {
                    RIDEV_REMOVE
                },
                hwndTarget: if want_raw_mouse {
                    ctx.hwnd
                } else {
                    HWND::default()
                },
            };
            if RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok()
            {
                ctx.raw_mouse_registered = want_raw_mouse;
            }
        }

        // 5. Laptop LCD brightness HUD monitor (ONLY on laptops with \\.\LCD + show_system_huds; 0 timers on desktops!)
        let want_bright = ctx.has_laptop_lcd && ctx.ui.config.show_system_huds && on_screen;
        if want_bright && !ctx.brightness_timer_on {
            // Changed while hidden: nothing to announce.
            ctx.last_brightness = None;
            let _ = SetTimer(ctx.hwnd, TIMER_BRIGHTNESS_ID, 450, None);
            ctx.brightness_timer_on = true;
        } else if !want_bright && ctx.brightness_timer_on {
            let _ = KillTimer(ctx.hwnd, TIMER_BRIGHTNESS_ID);
            ctx.brightness_timer_on = false;
        }
    }
}

/// Stretches the window over the top of the main monitor and reserves the bar's strip there as an
/// AppBar. The Island UI is only shifted to stay centered, and lifted slightly so the collapsed
/// pill sits vertically centered inside the bar bubble.
/// The bar is drawn at size `k`; its strip is reserved again only with `reserve` (not while
/// the size is being dragged, so the windows below don't jump at each step).
/// Returns `(phys_w, phys_h, win_rect, monitor_dpi)`.
fn position_window(hwnd: HWND, fallback_dpi: f32, k: f32, reserve: bool) -> (u32, u32, RECT, f32) {
    let (mon, mon_dpi) = get_primary_monitor_info(fallback_dpi);
    let scale = (mon_dpi / 96.0).max(1.0);
    let island_w = (CANVAS_W * scale).round() as i32;
    let phys_w = mon.right - mon.left;
    let phys_h = (CANVAS_H * scale).round() as i32;
    let granted_top = match topbar::granted_top(hwnd, mon).filter(|_| !reserve) {
        Some(top) => top,
        None => topbar::reserve(hwnd, mon, scale, k),
    };
    let final_x = mon.left;
    let offset_y = topbar::island_offset_y(k);
    let final_y = granted_top + (offset_y * scale).round() as i32;
    topbar::set_layout(topbar::Layout {
        offset_x: ((phys_w - island_w) / 2) as f32 / scale,
        bar_x: topbar::MARGIN_X * k,
        bar_y: topbar::MARGIN_TOP * k - offset_y,
        bar_w: phys_w as f32 / scale - topbar::MARGIN_X * k * 2.0,
        bar_h: topbar::BAR_H * k,
        k,
    });

    let rect = RECT {
        left: final_x,
        top: final_y,
        right: final_x + phys_w,
        bottom: final_y + phys_h,
    };
    place_below(hwnd, seat_now(), rect, SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
    (phys_w as u32, phys_h as u32, rect, mon_dpi)
}

/// Places the window again after the display, its scaling or another AppBar changed.
fn reposition(ctx: &mut AppContext, dpi: f32) {
    let k = ctx.ui.bar_size();
    let (_, _, rect, actual_dpi) = position_window(ctx.hwnd, dpi, k, true);
    ctx.dpi = actual_dpi;
    ctx.win_rect = rect;
    ctx.ui.dirty = true;
    refresh_monitor_hz(ctx);
    sync_timers(ctx);
}

/// How far below the Top Bar the pointer counts as near it (DIPs).
const NEAR_BAR_DIP: f32 = 64.0;

/// Top Bar: while nothing reaches below the bar (no popup, calendar, grown Island or banner) and
/// the pointer is not near it, the window is cut down to the bar's strip, so Windows composes
/// and blurs only that strip whenever what is behind changes (a window maximizing, a video). It
/// gets its full height back as soon as the pointer comes near the bar (popups open only after
/// the hover delay, so the window is already full when they animate) or a frame draws below the
/// bar, and is cut down a moment after neither is the case. The swap chain keeps its full size.
/// Returns how long until the window is due to be cut down.
fn fit_window_height(ctx: &mut AppContext, now: Instant) -> Option<u64> {
    const PAD_DIP: f32 = 24.0;
    const SHRINK_AFTER: std::time::Duration = std::time::Duration::from_millis(400);
    let full_h = ctx.win_rect.bottom - ctx.win_rect.top;
    let scale = (ctx.dpi / 96.0).max(1.0);
    let bar_only = topbar::layout()
        .filter(|_| ctx.visible && !ctx.hidden_by_fullscreen)
        .filter(|_| !ctx.cursor_near_bar && !ctx.pill_pressed)
        .map(|l| l.bar_y + l.bar_h + PAD_DIP)
        .filter(|&strip| ctx.ui.content_bottom <= strip);
    let (want_h, left) = match bar_only {
        Some(strip) => {
            let since = *ctx.bar_only_since.get_or_insert(now);
            let left = SHRINK_AFTER.saturating_sub(now.duration_since(since));
            if left.is_zero() {
                (((strip * scale).ceil() as i32).min(full_h), None)
            } else {
                (full_h, Some(left.as_micros() as u64))
            }
        }
        None => {
            ctx.bar_only_since = None;
            (full_h, None)
        }
    };
    let mut rc = RECT::default();
    unsafe {
        if GetWindowRect(ctx.hwnd, &mut rc).is_ok() && rc.bottom - rc.top != want_h {
            let _ = SetWindowPos(
                ctx.hwnd,
                None,
                0,
                0,
                ctx.win_rect.right - ctx.win_rect.left,
                want_h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }
    left
}

fn set_click_through(hwnd: HWND, ignore: bool) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let base = (ex & !(WS_EX_APPWINDOW.0 as i32))
            | (WS_EX_TOOLWINDOW.0 as i32)
            | (WS_EX_NOREDIRECTIONBITMAP.0 as i32);
        let next = if ignore {
            base | (WS_EX_TRANSPARENT.0 as i32) | (WS_EX_LAYERED.0 as i32)
        } else {
            base & !((WS_EX_TRANSPARENT.0 as i32) | (WS_EX_LAYERED.0 as i32))
        };
        if next != ex {
            SetWindowLongW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

fn set_window_focusable(hwnd: HWND, focusable: bool) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let cleaned = (ex & !(WS_EX_APPWINDOW.0 as i32))
            | (WS_EX_TOOLWINDOW.0 as i32)
            | (WS_EX_NOREDIRECTIONBITMAP.0 as i32);
        let next = if focusable {
            cleaned & !(WS_EX_NOACTIVATE.0 as i32)
        } else {
            cleaned | (WS_EX_NOACTIVATE.0 as i32)
        };
        SetWindowLongW(hwnd, GWL_EXSTYLE, next);
        if focusable {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn apply_ghost_mode(hwnd: HWND, ghost: bool) {
    unsafe {
        let affinity = if ghost {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
    }
}

/// Evaluates pointer hit-testing directly on the UI thread with ZERO background polling thread,
/// ZERO Mutex locks, and ZERO PostMessageW hops!
/// Returns `true` if the cursor moved since the previous check.
fn evaluate_hover_from_cursor(ctx: &mut AppContext, force: bool) -> bool {
    if ctx.pill_pressed {
        if ctx.click_through {
            set_click_through(ctx.hwnd, false);
            ctx.click_through = false;
        }
        return false;
    }
    if !ctx.visible || ctx.hidden_by_fullscreen {
        return false;
    }

    let now = Instant::now();
    if !force {
        let min_us = if ctx.cursor_in_halo {
            let hz = ctx.perf.hit_test_hz.load(Ordering::Relaxed).clamp(30, 500) as u64;
            (1_000_000 / hz).max(1_800)
        } else {
            20_000 // Cap high-polling 4000Hz gaming mice to <=50 checks/sec when far from Island
        };
        let next = ctx.last_hit_check + std::time::Duration::from_micros(min_us);
        if now < next {
            ctx.hit_check_at = Some(next);
            return false;
        }
    }
    ctx.last_hit_check = now;
    ctx.hit_check_at = None;

    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt).is_err() } {
        return false;
    }
    let moved = ctx.last_cursor_pt != Some((pt.x, pt.y));
    if !force && !moved {
        return false;
    }
    ctx.last_cursor_pt = Some((pt.x, pt.y));

    let scale = (ctx.dpi as f64 / 96.0).max(1.0);
    let halo = (140.0 * scale) as i32;
    let wr = ctx.win_rect;
    let in_halo = pt.x >= (wr.left - halo)
        && pt.x <= (wr.right + halo)
        && pt.y >= (wr.top - halo)
        && pt.y <= (wr.bottom + halo);
    ctx.cursor_in_halo = in_halo;

    let lx = (pt.x - wr.left) as f64 / scale - topbar::island_dx() as f64;
    let ly = (pt.y - wr.top) as f64 / scale;
    // On or just below the Top Bar: give the window its full height now, before any popup
    // there can open (they wait for the hover delay), so it never resizes under an animation.
    let near = topbar::layout().is_some_and(|l| {
        pt.x >= wr.left && pt.x < wr.right && ly < (l.bar_y + l.bar_h + NEAR_BAR_DIP) as f64
    });
    if near != ctx.cursor_near_bar {
        ctx.cursor_near_bar = near;
        fit_window_height(ctx, now);
    }
    let inside = if in_halo {
        let cap = ctx.ui.hover_hit_rect();
        let pad = 2.0;
        lx >= (cap.x as f64 - pad)
            && lx <= ((cap.x + cap.w) as f64 + pad)
            && ly >= (cap.y as f64 - pad)
            && ly <= ((cap.y + cap.h) as f64 + pad)
    } else {
        false
    };
    // Top Bar notification chip (right end of the bar)
    let inside_chip = ctx
        .ui
        .notif_chip_hit_rect()
        .is_some_and(|c| c.contains(lx as f32, ly as f32));
    ctx.ui.set_notif_chip_hover(inside_chip);
    // Top Bar date pill / calendar popup
    let inside_cal = ctx.ui.calendar_hit(lx as f32, ly as f32);
    ctx.ui.set_calendar_hover(inside_cal);
    // Top Bar RAM / CPU pills (click = Task Manager)
    let inside_sys = ctx.ui.bar_sys_hit(lx as f32, ly as f32);
    // Top Bar widget pills (Recycle Bin, Bluetooth, Wi-Fi, System Monitor) and their popup
    let inside_pop = ctx.ui.update_bar_pop_hover(lx as f32, ly as f32);

    let ctrl_now = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
    ctx.ctrl_held = ctrl_now;
    // The bar takes the mouse over its whole length, down to where windows start: a click on an
    // empty part must not reach what lies behind (another bar there acted on it).
    let on_bar = topbar::layout().is_some_and(|l| {
        pt.x >= wr.left
            && pt.x < wr.right
            && pt.y >= wr.top
            && ly < (l.bar_y + l.bar_h + topbar::MARGIN_BOTTOM * l.k) as f64
    });
    ctx.on_bare_bar = on_bar && !(inside || inside_chip || inside_cal || inside_sys || inside_pop);
    let pass_through = ctx.ui.config.ctrl_click_through
        && ctrl_now
        && (inside || on_bar)
        && !ctx.ui.show_studio();
    if ctx.ui.ctrl_passthrough != pass_through {
        ctx.ui.ctrl_passthrough = pass_through;
        ctx.ui.dirty = true;
    }

    let should_ignore =
        !(on_bar || inside || inside_chip || inside_cal || inside_sys || inside_pop) || pass_through;
    if ctx.click_through != should_ignore {
        set_click_through(ctx.hwnd, should_ignore);
        ctx.click_through = should_ignore;
        if !should_ignore {
            // Reinforce TOPMOST when entering Island so borderless games never steal hover/clicks.
            raise_topmost(ctx.hwnd);
        }
    }
    let island_hover = inside && !pass_through;
    if ctx.island_hover != island_hover {
        ctx.island_hover = island_hover;
        if island_hover {
            ctx.ui.on_hover_enter();
        } else {
            ctx.ui.on_hover_leave();
        }
    }
    moved
}

fn set_hover_guard_ms(ctx: &mut AppContext, ms: u32) {
    if ctx.hover_guard_ms != ms {
        ctx.hover_guard_ms = ms;
        unsafe {
            if ms == 0 {
                let _ = KillTimer(ctx.hwnd, TIMER_FALLBACK_HIT_ID);
            } else {
                let _ = SetTimer(ctx.hwnd, TIMER_FALLBACK_HIT_ID, ms, None);
            }
        }
    }
}

fn check_fullscreen_state(ctx: &mut AppContext) {
    if !ctx.visible || ctx.ui.settings_open {
        return;
    }
    let should_hide =
        ctx.ui.config.fullscreen_auto_hide && system::is_fullscreen_app_active(ctx.hwnd);
    if should_hide && !ctx.hidden_by_fullscreen {
        ctx.hidden_by_fullscreen = true;
        ctx.ui.expanded = false;
        ctx.ui.audio_picker_open = false;
        unsafe {
            let _ = ShowWindow(ctx.hwnd, SW_HIDE);
        }
        sync_timers(ctx);
    } else if !should_hide && ctx.hidden_by_fullscreen {
        ctx.hidden_by_fullscreen = false;
        show_bar(ctx.hwnd);
        ctx.ui.dirty = true;
        sync_timers(ctx);
    }
}

/// Event-driven WinEventHook callback fired instantly (<1ms) on foreground changes: posts an
/// asynchronous check to our UI queue and returns immediately so Alt+Tab (especially from
/// Chromium/Chrome) NEVER experiences synchronous DWM or Z-order stalls!
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND {
        return;
    }
    let target_hwnd = with_ctx(|ctx| ctx.hwnd);
    if let Some(hwnd) = target_hwnd {
        let _ = PostMessageW(hwnd, WM_APP_FOREGROUND_CHECK, WPARAM(0), LPARAM(0));
    }
}

/// Fetches the icon of the app playing, once per app (and monitor DPI).
fn request_media_icon(ctx: &mut AppContext, hwnd: HWND, info: &crate::media::MediaInfo) {
    // The shell's icons have a see-through margin that is cut off: ask for a little more.
    let px = (crate::ui::MEDIA_ICON * 1.25 * ctx.dpi / 96.0).ceil() as i32;
    let cur = &ctx.ui.media_icon_for;
    if info.raw_app_id.is_empty() || (cur.0 == info.raw_app_id && cur.1 == px) {
        return;
    }
    let key = (info.raw_app_id.clone(), px);
    ctx.ui.media_icon_for = key.clone();
    ctx.ui.media_icon = None;
    ctx.ui.media_icon_png = None;
    let h = hwnd.0 as isize;
    crate::notifications::fetch_media_app_icon(key.0.clone(), info.app_name.clone(), px, move |png| {
        if let Ok(mut m) = MEDIA_ICON_READY.lock() {
            *m = Some((key, png));
        }
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_APP_MEDIA_ICON, WPARAM(0), LPARAM(0));
        }
    });
}

fn sync_lyrics_request(ctx: &mut AppContext) {
    if ctx.ui.config.show_lyrics
        && ctx.ui.media.has_session
        && !ctx.ui.media.title.trim().is_empty()
        && !media::is_lyricless_web_media(&ctx.ui.media)
    {
        let tab_title = ctx
            .ui
            .media
            .browser_tab_hint
            .as_ref()
            .map(|h| h.tab_title.as_str())
            .filter(|s| !s.is_empty());
        let source_hint_owned: std::borrow::Cow<'_, str> = match tab_title {
            Some(t) if t.to_ascii_lowercase().contains("youtube") => std::borrow::Cow::Borrowed(t),
            Some(t) => std::borrow::Cow::Owned(format!("{t} | {}", ctx.ui.media.app_name)),
            None => std::borrow::Cow::Borrowed(&ctx.ui.media.app_name),
        };
        let source_hint = source_hint_owned.as_ref();
        let video_id = ctx
            .ui
            .media
            .browser_tab_hint
            .as_ref()
            .and_then(|h| h.video_id.as_deref());
        ctx.lyrics_ctrl.request(
            &ctx.ui.media.title,
            &ctx.ui.media.artist,
            &ctx.ui.media.album,
            ctx.ui.media.duration_secs,
            source_hint,
            video_id,
        );
    } else {
        ctx.lyrics_ctrl.clear();
    }
}

/// Session ids of the media apps the user hid from the island.
fn hidden_media_ids(cfg: &config::AppConfig) -> Vec<String> {
    cfg.media_hidden.iter().map(|h| h.id.clone()).collect()
}

fn apply_effects(ctx: &mut AppContext, effects: Vec<UiEffect>) {
    for eff in effects {
        match eff {
            UiEffect::SaveConfig => {
                let _ = config::save_config(&ctx.ui.config);
                ctx.perf.update_from_config(&ctx.ui.config);
                ctx.ui.hardware = ctx.perf.profile(&ctx.ui.config);
                refresh_kbd(ctx, false);
                let prev_sys = ctx
                    .sys_ctrl
                    .active_flag
                    .swap(ctx.ui.config.show_sys_stats, Ordering::Relaxed);
                let prev_bat = ctx
                    .sys_ctrl
                    .battery_flag
                    .swap(ctx.ui.config.show_battery, Ordering::Relaxed);
                let prev_priv = ctx
                    .sys_ctrl
                    .privacy_flag
                    .swap(ctx.ui.config.show_privacy_dots, Ordering::Relaxed);
                let prev_notif = ctx
                    .notif_ctrl
                    .enabled_flag
                    .swap(ctx.ui.config.show_notifications, Ordering::Relaxed);
                if prev_notif != ctx.ui.config.show_notifications {
                    let _ = ctx.notif_ctrl.wake_tx.send(NotifWake::ConfigChanged);
                }
                ctx.shell_ctrl
                    .set_banner_guard(ctx.ui.config.show_notifications);
                ctx.media_ctrl
                    .set_web_browsing_mode(ctx.ui.config.web_browsing_mode);
                ctx.media_ctrl.set_find_covers(ctx.ui.config.find_covers);
                ctx.updater.send(crate::update::Cmd::Auto(ctx.ui.config.check_updates));
                ctx.media_ctrl
                    .set_hidden_apps(hidden_media_ids(&ctx.ui.config));
                if (ctx.ui.config.show_sys_stats && !prev_sys)
                    || (ctx.ui.config.show_battery && !prev_bat)
                    || (ctx.ui.config.show_privacy_dots && !prev_priv)
                {
                    ctx.sys_ctrl.trigger_refresh();
                }
                if !ctx.ui.config.fullscreen_auto_hide && ctx.hidden_by_fullscreen && ctx.visible {
                    ctx.hidden_by_fullscreen = false;
                    show_bar(ctx.hwnd);
                }
                sync_lyrics_request(ctx);
                sync_timers(ctx);
            }
            UiEffect::SetFocusable(f) => {
                set_window_focusable(ctx.hwnd, f);
            }
            UiEffect::MediaCmd(cmd) => {
                ctx.media_ctrl.send(cmd);
            }
            UiEffect::SetVolume(lvl) => {
                if let Ok(next) = audio::set_volume(lvl) {
                    ctx.ui.volume = next;
                }
            }
            UiEffect::AdjustVolume(delta) => {
                if let Ok(next) = audio::adjust_volume(delta) {
                    ctx.ui.on_volume_external(next);
                }
            }
            UiEffect::ToggleMute => {
                if let Ok(next) = audio::toggle_mute() {
                    ctx.ui.volume = next;
                }
            }
            UiEffect::SetMicVolume(lvl) => {
                if let Ok(next) = audio::set_mic_volume(lvl) {
                    ctx.ui.mic = Some(next);
                }
            }
            UiEffect::ToggleMicMute => {
                if let Ok(next) = audio::toggle_mic_mute() {
                    ctx.ui.mic = Some(next);
                    ctx.ui.dirty = true;
                }
            }
            UiEffect::LockWorkstation => {
                #[link(name = "user32")]
                extern "system" {
                    fn LockWorkStation() -> i32;
                }
                unsafe {
                    LockWorkStation();
                }
            }
            UiEffect::Power(restart) => system::power_off(restart),
            UiEffect::RefreshAudio => {
                // Asked for as the media popup opens: on this thread it would hold up the opening.
                let hwnd_raw = ctx.hwnd.0 as isize;
                let _ = std::thread::Builder::new()
                    .name("audio-read".to_string())
                    .stack_size(256 * 1024)
                    .spawn(move || {
                        let read = audio::read_all();
                        if let Ok(mut g) = AUDIO_READ.lock() {
                            *g = Some(read);
                        }
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_APP_AUDIO_READ,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            UiEffect::SetAudioInputDevice(id) => {
                let hwnd_raw = ctx.hwnd.0 as isize;
                let _ = std::thread::Builder::new()
                    .name("audio-in-switch".to_string())
                    .stack_size(256 * 1024)
                    .spawn(move || {
                        let _ = audio::set_default_input_device(&id);
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_APP_AUDIO_DEVICES,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            UiEffect::SetAudioOutputDevice(id) => {
                let hwnd_raw = ctx.hwnd.0 as isize;
                let devs_ref = ctx.audio_devices_latest.clone();
                let vol_ref = ctx.volume_latest.clone();
                let _ = std::thread::Builder::new()
                    .name("audio-switch".to_string())
                    .stack_size(256 * 1024)
                    .spawn(move || {
                        let _ = audio::set_default_output_device(&id);
                        let devs = audio::list_output_devices();
                        if let Ok(mut g) = devs_ref.lock() {
                            *g = devs;
                        }
                        if let Ok(v) = audio::get_volume() {
                            if let Ok(mut g) = vol_ref.lock() {
                                *g = v;
                            }
                        }
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_APP_AUDIO_DEVICES,
                                WPARAM(0),
                                LPARAM(0),
                            );
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_APP_VOLUME,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            UiEffect::OpenRecycleBin => crate::widgets_win::open_recycle_bin(),
            UiEffect::EmptyRecycleBin => ctx.widgets_ctrl.empty_recycle_bin(),
            UiEffect::WifiRescan => ctx.widgets_ctrl.rescan_wifi(),
            UiEffect::SetBluetooth(on) => ctx.widgets_ctrl.set_bluetooth(on),
            UiEffect::Update(cmd) => ctx.updater.send(cmd),
            UiEffect::OpenSettings(uri) => crate::widgets_win::open_settings(uri),
            UiEffect::EndApp(pids) => {
                crate::widgets_win::end_app(&pids);
                ctx.widgets_ctrl.refresh();
            }
            UiEffect::WidgetWant(w) => {
                // The keyboard popup is read here; the worker has nothing to keep fresh for it.
                if w == crate::widgets::WANT_KBD {
                    refresh_kbd(ctx, true);
                    ctx.widgets_ctrl.set_want(crate::widgets::WANT_NONE);
                } else {
                    ctx.widgets_ctrl.set_want(w);
                }
            }
            UiEffect::SetKbdLayout(id) => {
                crate::kbd_win::activate(id);
                unsafe {
                    let _ = SetTimer(ctx.hwnd, TIMER_KBD_ID, 150, None);
                }
            }
            UiEffect::WifiCmd(c) => ctx.widgets_ctrl.wifi_cmd(c),
            UiEffect::CopyLook(code) => {
                if crate::clipboard_win::set_text(ctx.hwnd, &code) {
                    ctx.ui.look_copied();
                }
            }
            UiEffect::CopyText(text) => {
                crate::clipboard_win::set_text(ctx.hwnd, &text);
            }
            UiEffect::PasteText => {
                if let Some(text) = crate::clipboard_win::get_text(ctx.hwnd) {
                    ctx.ui.paste_text(&text);
                }
            }
            UiEffect::PasteLook => {
                let text = crate::clipboard_win::get_text(ctx.hwnd);
                let eff = ctx.ui.paste_look(text.as_deref());
                apply_effects(ctx, eff);
            }
            UiEffect::TrayClick(key, click) => {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                ctx.shell_ctrl.tray_click(key, click, (pt.x, pt.y));
            }
            UiEffect::ApplyGhostMode(on) => {
                apply_ghost_mode(ctx.hwnd, on);
            }
            UiEffect::ApplyStartWithWindows(on) => {
                // schtasks takes ~0.1-0.2s: keep the click smooth and register in the background.
                std::thread::spawn(move || {
                    let _ = system::set_start_with_windows(on);
                });
                let (path, host) = if on { autostart_identity() } else { Default::default() };
                ctx.ui.config.start_with_windows = on;
                ctx.ui.config.autostart_path = path;
                ctx.ui.config.autostart_host = host;
            }
            UiEffect::ActivateNotification(n) => notifications::activate_notification_target(*n),
            UiEffect::ActivateMediaSource => {
                if ctx.ui.media.has_session {
                    notifications::activate_media_target(
                        &ctx.ui.media.raw_app_id,
                        &ctx.ui.media.app_name,
                        &ctx.ui.media.title,
                        &ctx.ui.media.artist,
                        &ctx.ui.media.album,
                        ctx.ui.media.is_playing,
                        ctx.ui.media.browser_tab_hint.clone(),
                    );
                }
            }
            UiEffect::OpenFilePath(path) => {
                system::open_file_path(&path);
            }
            UiEffect::StartFileDragOut(path) => {
                ctx.pending_drag_out_path = Some(path);
            }
            UiEffect::TrimRam => {
                ctx.pending_gpu_trim = true;
                ctx.pending_manual_trim = ctx.ui.expanded;
            }
            UiEffect::TrimRamNow => {
                ctx.pending_gpu_trim = true;
                ctx.pending_manual_trim = true;
            }
            UiEffect::ResetConfig => {
                let mut def = AppConfig::default();
                std::thread::spawn(|| {
                    let _ = system::set_start_with_windows(false);
                });
                def.start_with_windows = false;
                // The looks the user saved are theirs, like the reminders.
                def.looks = std::mem::take(&mut ctx.ui.config.looks);
                let _ = config::save_config(&def);
                ctx.ui.config = def;
                apply_ghost_mode(ctx.hwnd, false);
                ctx.sys_ctrl
                    .active_flag
                    .store(ctx.ui.config.show_sys_stats, Ordering::Relaxed);
                ctx.sys_ctrl
                    .battery_flag
                    .store(ctx.ui.config.show_battery, Ordering::Relaxed);
                ctx.sys_ctrl
                    .privacy_flag
                    .store(ctx.ui.config.show_privacy_dots, Ordering::Relaxed);
                ctx.notif_ctrl
                    .enabled_flag
                    .store(ctx.ui.config.show_notifications, Ordering::Relaxed);
                let _ = ctx.notif_ctrl.wake_tx.send(NotifWake::ConfigChanged);
                ctx.updater.send(crate::update::Cmd::Auto(ctx.ui.config.check_updates));
                ctx.shell_ctrl
                    .set_banner_guard(ctx.ui.config.show_notifications);
                ctx.sys_ctrl.trigger_refresh();
                ctx.perf.update_from_config(&ctx.ui.config);
                ctx.ui.hardware = ctx.perf.profile(&ctx.ui.config);
                reposition(ctx, ctx.dpi);
            }
        }
    }
}

fn mouse_xy(lparam: LPARAM, dpi: f32) -> (f32, f32) {
    let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
    let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let scale = (dpi / 96.0).max(1.0);
    // Window px -> Island DIPs (Top Bar mode shifts the unchanged Island UI to the middle).
    (x_px / scale - topbar::island_dx(), y_px / scale)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            with_ctx(|ctx| {
                ctx.last_raw_input_at = Instant::now();
                let caps_now = (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0;
                if caps_now != ctx.caps_lock_on {
                    ctx.caps_lock_on = caps_now;
                    ctx.ui.on_system_hud(SystemHudKind::CapsLock(caps_now));
                }
                let num_now = (GetKeyState(VK_NUMLOCK.0 as i32) & 1) != 0;
                if num_now != ctx.num_lock_on {
                    ctx.num_lock_on = num_now;
                    ctx.ui.on_system_hud(SystemHudKind::NumLock(num_now));
                }
                let ctrl_now = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
                let ctrl_changed = ctrl_now != ctx.ctrl_held;
                evaluate_hover_from_cursor(ctx, ctrl_changed);
                if ctx.hover_guard_ms == 16 {
                    set_hover_guard_ms(ctx, 120);
                }
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            let mut dropped = Vec::with_capacity(count as usize);
            let mut buf = vec![0u16; 512];
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if len > 0 && len < buf.len() {
                    if let Ok(path) = String::from_utf16(&buf[..len]) {
                        dropped.push(path);
                    }
                }
            }
            DragFinish(hdrop);
            if !dropped.is_empty() {
                with_ctx(|ctx| {
                    let eff = ctx.ui.on_files_dropped(dropped);
                    apply_effects(ctx, eff);
                    evaluate_hover_from_cursor(ctx, true);
                    sync_timers(ctx);
                });
            }
            LRESULT(0)
        }
        WM_DEVICECHANGE => {
            if wparam.0 == DBT_DEVICEARRIVAL || wparam.0 == DBT_DEVICEREMOVECOMPLETE {
                with_ctx(|ctx| {
                    if ctx.ui.config.show_system_huds
                        && ctx.last_device_hud_at.elapsed().as_millis() >= 1_500
                    {
                        ctx.last_device_hud_at = Instant::now();
                        let kind = if wparam.0 == DBT_DEVICEARRIVAL {
                            SystemHudKind::DeviceConnected("Device Connected".to_string())
                        } else {
                            SystemHudKind::DeviceDisconnected("Device Disconnected".to_string())
                        };
                        ctx.ui.on_system_hud(kind);
                    }
                });
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            with_ctx(|ctx| {
                let (x, y) = mouse_xy(lparam, ctx.dpi);
                let eff = ctx.ui.on_mouse_move(x, y);
                apply_effects(ctx, eff);
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetCapture(hwnd);
            with_ctx(|ctx| {
                let (x, y) = mouse_xy(lparam, ctx.dpi);
                let (eff, on_pill) = ctx.ui.on_mouse_down(x, y);
                apply_effects(ctx, eff);
                sync_timers(ctx);
                ctx.pill_pressed = on_pill;
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // Taken first: letting go of the capture clears it (WM_CAPTURECHANGED), and the click
            // below would be lost.
            let pressed = with_ctx(|ctx| std::mem::take(&mut ctx.pill_pressed)).unwrap_or(false);
            let _ = ReleaseCapture();
            with_ctx(|ctx| {
                let (x, y) = mouse_xy(lparam, ctx.dpi);
                let eff = ctx.ui.on_tray_release(x, y, false);
                if !eff.is_empty() {
                    apply_effects(ctx, eff);
                    sync_timers(ctx);
                }
            });
            with_ctx(|ctx| {
                if pressed {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let now = Instant::now();
                    let is_dbl_click = ctx
                        .last_capsule_click
                        .map(|(prev_at, prev_pt, _)| {
                            now.duration_since(prev_at)
                                <= std::time::Duration::from_millis(520)
                                && (pt.x - prev_pt.x).abs() <= 14
                                && (pt.y - prev_pt.y).abs() <= 14
                        })
                        .unwrap_or(false);

                    if is_dbl_click {
                        let was_collapsed =
                            ctx.last_capsule_click.map(|(_, _, c)| c).unwrap_or(false);
                        ctx.last_capsule_click = None;
                        if ctx.ui.media.has_session && !ctx.ui.show_studio() {
                            notifications::activate_media_target(
                                &ctx.ui.media.raw_app_id,
                                &ctx.ui.media.app_name,
                                &ctx.ui.media.title,
                                &ctx.ui.media.artist,
                                &ctx.ui.media.album,
                                ctx.ui.media.is_playing,
                                ctx.ui.media.browser_tab_hint.clone(),
                            );
                            if was_collapsed && !ctx.ui.config.hover_to_open {
                                ctx.ui.expanded = false;
                                ctx.ui.dirty = true;
                            }
                        }
                    } else {
                        let was_collapsed = !ctx.ui.expanded;
                        ctx.last_capsule_click = Some((now, pt, was_collapsed));
                        ctx.ui.on_pill_click();
                    }
                    return;
                }
                ctx.last_capsule_click = None;
                let (x, _) = mouse_xy(lparam, ctx.dpi);
                let eff = ctx.ui.on_mouse_up(x);
                apply_effects(ctx, eff);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            with_ctx(|ctx| {
                if !ctx.on_bare_bar {
                    ctx.media_ctrl.send(MediaCommand::TogglePlay);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_ctx(|ctx| {
                if ctx.on_bare_bar {
                    return;
                }
                let eff = ctx.ui.on_wheel(delta);
                apply_effects(ctx, eff);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_ctx(|ctx| {
                let eff = ctx.ui.on_hwheel(delta);
                apply_effects(ctx, eff);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            with_ctx(|ctx| {
                let (x, y) = mouse_xy(lparam, ctx.dpi);
                let eff = ctx.ui.on_right_click(x, y);
                apply_effects(ctx, eff);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            with_ctx(|ctx| {
                let (x, y) = mouse_xy(lparam, ctx.dpi);
                let eff = ctx.ui.on_tray_release(x, y, true);
                apply_effects(ctx, eff);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Lost keyboard focus (another app clicked): leave the reminder input
            if wparam.0 & 0xFFFF == 0 {
                with_ctx(|ctx| {
                    let eff = ctx.ui.on_deactivated();
                    if !eff.is_empty() {
                        apply_effects(ctx, eff);
                        sync_timers(ctx);
                    }
                });
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN => {
            let key = match VIRTUAL_KEY(wparam.0 as u16) {
                VK_LEFT => Some(EditKey::Left),
                VK_RIGHT => Some(EditKey::Right),
                VK_HOME => Some(EditKey::Home),
                VK_END => Some(EditKey::End),
                VK_DELETE => Some(EditKey::Delete),
                _ => None,
            };
            let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(vk.0 as i32) } < 0;
            let mut taken = false;
            if let Some(key) = key {
                with_ctx(|ctx| taken = ctx.ui.on_edit_key(key, down(VK_SHIFT), down(VK_CONTROL)));
            }
            if taken {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                with_ctx(|ctx| {
                    let eff = ctx.ui.on_char(ch);
                    apply_effects(ctx, eff);
                });
            }
            LRESULT(0)
        }
        WM_APP_MEDIA => {
            with_ctx(|ctx| {
                let next_info = ctx.media_ctrl.latest.lock().ok().map(|mut m| {
                    let mut info = m.clone();
                    // Consume raw bytes immediately so `latest` holds ZERO compressed image RAM!
                    info.thumbnail_bytes = m.thumbnail_bytes.take();
                    info
                });
                if let Some(info) = next_info {
                    if !info.has_session || info.thumbnail_id == 0 {
                        ctx.ui.art = None;
                        ctx.ui.art_id = 0;
                    }
                    request_media_icon(ctx, hwnd, &info);
                    ctx.ui.on_media_update(info);
                    sync_lyrics_request(ctx);
                }
            });
            LRESULT(0)
        }
        WM_APP_MEDIA_ICON => {
            with_ctx(|ctx| {
                let ready = MEDIA_ICON_READY.lock().ok().and_then(|mut m| m.take());
                if let Some((_, png)) = ready.filter(|(key, _)| *key == ctx.ui.media_icon_for) {
                    ctx.ui.media_icon_png = png;
                    ctx.ui.dirty = true;
                }
            });
            LRESULT(0)
        }
        WM_APP_LYRICS => {
            with_ctx(|ctx| {
                if let Ok(lyr) = ctx.lyrics_ctrl.latest.lock() {
                    let data = lyr.clone();
                    drop(lyr);
                    ctx.ui.on_lyrics_update(data);
                }
            });
            LRESULT(0)
        }
        WM_APP_VOLUME => {
            let silent_sync = wparam.0 != 0;
            with_ctx(|ctx| {
                if let Ok(v) = ctx.volume_latest.lock() {
                    let vol = *v;
                    drop(v);
                    if silent_sync {
                        ctx.ui.volume = vol;
                        ctx.ui.dirty = true;
                    } else {
                        ctx.ui.on_volume_external(vol);
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_AUDIO_READ => {
            with_ctx(|ctx| {
                if let Some(read) = AUDIO_READ.lock().ok().and_then(|mut g| g.take()) {
                    if let Ok(mut g) = ctx.audio_devices_latest.lock() {
                        g.clone_from(&read.outputs);
                    }
                    ctx.ui.on_audio_read(read);
                }
            });
            LRESULT(0)
        }
        WM_APP_AUDIO_DEVICES => {
            with_ctx(|ctx| {
                if let Ok(devs) = ctx.audio_devices_latest.lock() {
                    let new_devs = devs.clone();
                    drop(devs);
                    let next_bt: Vec<String> = new_devs
                        .iter()
                        .filter(|d| d.is_bluetooth)
                        .map(|d| d.name.clone())
                        .collect();
                    if !ctx.prev_bt_names.is_empty() || !ctx.ui.audio_devices.is_empty() {
                        if let Some(added) =
                            next_bt.iter().find(|n| !ctx.prev_bt_names.contains(n))
                        {
                            ctx.last_device_hud_at = Instant::now();
                            ctx.ui.on_system_hud(SystemHudKind::DeviceConnected(added.clone()));
                        } else if let Some(removed) =
                            ctx.prev_bt_names.iter().find(|n| !next_bt.contains(n))
                        {
                            ctx.last_device_hud_at = Instant::now();
                            ctx.ui
                                .on_system_hud(SystemHudKind::DeviceDisconnected(removed.clone()));
                        }
                    }
                    ctx.prev_bt_names = next_bt;
                    ctx.ui.audio_devices = new_devs;
                    // Microphones too (default mic may have changed) + the mic row level
                    ctx.ui.audio_inputs = audio::list_input_devices();
                    ctx.ui.mic = audio::get_mic_volume().ok();
                    ctx.ui.dirty = true;
                }
            });
            LRESULT(0)
        }
        WM_APP_NOTIFICATION => {
            with_ctx(|ctx| {
                let banner = ctx
                    .notif_ctrl
                    .latest
                    .lock()
                    .ok()
                    .and_then(|mut g| g.take());
                if let Some(b) = banner {
                    ctx.ui.on_notification(b);
                }
            });
            LRESULT(0)
        }
        WM_APP_STATS => {
            with_ctx(|ctx| {
                if let Ok(s) = ctx.sys_ctrl.latest.lock() {
                    ctx.ui.stats = s.clone();
                    ctx.ui.push_stats_history();
                    ctx.widgets_ctrl
                        .set_gpu_pill(ctx.ui.bar_mode && ctx.ui.config.show_sys_stats);
                    ctx.ui.hardware.app_ram_mb = perf::read_app_ram_mb();
                    ctx.ui.stats_changed();
                }
            });
            LRESULT(0)
        }
        WM_APP_SHELL => {
            with_ctx(|ctx| {
                let changed = ctx.shell_ctrl.take_changes();
                if changed & crate::shell_win::CHANGED_ACTIVE != 0 {
                    ctx.ui.set_active_window(ctx.shell_ctrl.active());
                    refresh_kbd(ctx, false);
                }
                if changed & crate::shell_win::CHANGED_TRAY != 0 {
                    ctx.ui.set_tray_items(ctx.shell_ctrl.tray_items());
                }
                if changed & crate::shell_win::CHANGED_MENU_DONE != 0 {
                    ctx.ui.tray_menu_done();
                }
                if changed & crate::shell_win::CHANGED_ZALO != 0 {
                    if let Some(mut b) = ctx.shell_ctrl.take_zalo() {
                        b.body = i18n::tr(i18n::Lang::from_code(&ctx.ui.config.language))
                            .new_message
                            .to_string();
                        if ctx.ui.config.show_notifications {
                            ctx.ui.on_notification(b);
                        }
                    }
                }
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_APP_WIDGETS => {
            with_ctx(|ctx| {
                let data = ctx.widgets_ctrl.latest.lock().ok().map(|d| d.clone());
                if let Some(d) = data {
                    ctx.ui.on_bar_data(d);
                    sync_timers(ctx);
                }
            });
            LRESULT(0)
        }
        WM_APP_UPDATE => {
            with_ctx(|ctx| {
                let news = ctx.updater.news();
                ctx.ui.on_update_news(news);
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let saver_changed = wparam.0 == PBT_POWERSETTINGCHANGE as usize
                && system::note_power_setting(lparam.0 as *const _);
            if saver_changed || wparam.0 == PBT_APMPOWERSTATUSCHANGE as usize {
                with_ctx(|ctx| {
                    if ctx.ui.config.show_battery {
                        let (has_battery, battery_percent, is_charging, battery_held, energy_saver) =
                            system::read_power();
                        if ctx.ui.stats.has_battery != has_battery
                            || ctx.ui.stats.battery_percent != battery_percent
                            || ctx.ui.stats.is_charging != is_charging
                            || ctx.ui.stats.battery_held != battery_held
                            || ctx.ui.stats.energy_saver != energy_saver
                        {
                            ctx.ui.stats.has_battery = has_battery;
                            ctx.ui.stats.battery_percent = battery_percent;
                            ctx.ui.stats.is_charging = is_charging;
                            ctx.ui.stats.battery_held = battery_held;
                            ctx.ui.stats.energy_saver = energy_saver;
                            ctx.ui.stats_changed();
                        }
                        // The stats thread too: its next reading replaces the one shown here.
                        ctx.sys_ctrl.trigger_refresh();
                    }
                });
            }
            LRESULT(1)
        }
        WM_TIMER => {
            with_ctx(|ctx| {
                if wparam.0 == TIMER_CLOCK_ID {
                    // Re-arm for exact next minute boundary (:00) â€” only 1 wake/min!
                    let _ = SetTimer(
                        ctx.hwnd,
                        TIMER_CLOCK_ID,
                        clock_tick_ms(ctx.clock_timer_fast),
                        None,
                    );
                    ctx.ui.clock_ticked();
                    // Fallback for a missed shell-hook notice: one cheap read a second.
                    refresh_kbd(ctx, false);
                } else if wparam.0 == TIMER_APPBAR_ID {
                    ctx.appbar_checks = ctx.appbar_checks.saturating_sub(1);
                    if topbar::is_kept() || ctx.appbar_checks == 0 {
                        let _ = KillTimer(ctx.hwnd, TIMER_APPBAR_ID);
                    } else {
                        topbar::forget();
                        reposition(ctx, ctx.dpi);
                    }
                } else if wparam.0 == TIMER_KBD_ID {
                    let _ = KillTimer(ctx.hwnd, TIMER_KBD_ID);
                    refresh_kbd(ctx, false);
                } else if wparam.0 == TIMER_STUDIO_HW_ID {
                    if ctx.ui.show_studio() {
                        ctx.ui.hardware = ctx.perf.profile(&ctx.ui.config);
                        ctx.ui.dirty = true;
                    } else {
                        sync_timers(ctx);
                    }
                } else if wparam.0 == TIMER_STARTUP_TRIM_ID {
                    let _ = KillTimer(ctx.hwnd, TIMER_STARTUP_TRIM_ID);
                    ctx.pending_gpu_trim = true;
                } else if wparam.0 == TIMER_RAM_TRIM_ID {
                    // Only run heavy OS/DXGI page eviction once per idle stretch when paused/idle
                    // so active lyric transitions NEVER suffer soft-page-faults or repeated GPU cache churn!
                    if !ctx.idle_trimmed
                        && !ctx.ui.expanded
                        && !ctx.ui.media.is_playing
                        && ctx.ui.config.memory_mode != "performance"
                    {
                        ctx.pending_gpu_trim = true;
                    }
                } else if wparam.0 == TIMER_FULLSCREEN_ID {
                    check_fullscreen_state(ctx);
                } else if wparam.0 == TIMER_BRIGHTNESS_ID {
                    if let Some(b) = system::read_laptop_brightness() {
                        if ctx.last_brightness != Some(b) {
                            let had_prev = ctx.last_brightness.is_some();
                            ctx.last_brightness = Some(b);
                            if had_prev {
                                ctx.ui.on_system_hud(SystemHudKind::Brightness(b));
                            }
                        }
                    }
                } else if wparam.0 == TIMER_FALLBACK_HIT_ID {
                    // Hybrid in-game / Admin-window hover guard:
                    // Only boost to 16ms when WM_INPUT is silent AND the cursor actually moved
                    // (never lock at 62.5Hz while the cursor is stationary near the Island!).
                    let raw_silent = ctx.last_raw_input_at.elapsed().as_millis() >= 150;
                    if raw_silent {
                        let ctrl_now = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
                        let ctrl_changed = ctrl_now != ctx.ctrl_held;
                        let moved = evaluate_hover_from_cursor(ctx, ctrl_changed);
                        if moved {
                            set_hover_guard_ms(ctx, 16);
                        } else if ctx.hover_guard_ms != 120 {
                            set_hover_guard_ms(ctx, 120);
                        }
                    } else if ctx.hover_guard_ms != 120 {
                        set_hover_guard_ms(ctx, 120);
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_REVEAL => {
            with_ctx(|ctx| {
                if !ctx.visible || ctx.hidden_by_fullscreen {
                    show_bar(ctx.hwnd);
                    ctx.visible = true;
                    ctx.hidden_by_fullscreen = false;
                }
                raise_topmost(ctx.hwnd);
                ctx.ui.expanded = true;
                ctx.ui.settings_open = false;
                ctx.ui.audio_picker_open = false;
                ctx.ui.dirty = true;
                sync_timers(ctx);
            });
            LRESULT(0)
        }
        WM_APP_FOREGROUND_CHECK => {
            with_ctx(|ctx| {
                check_fullscreen_state(ctx);
                keep_seat(ctx.hwnd);
            });
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                // Defer menu display via PostMessageW so Windows 11's System Tray Overflow XAML
                // flyout finishes its click transition first and APP_CTX is guaranteed unborrowed.
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let should_post = with_ctx(|ctx| {
                    if ctx.last_tray_menu_at.elapsed().as_millis() < 220 {
                        return false;
                    }
                    ctx.last_tray_menu_at = Instant::now();
                    ctx.pending_tray_pt = Some(pt);
                    true
                })
                .unwrap_or(true);
                if should_post {
                    let _ = PostMessageW(hwnd, WM_APP_TRAY_MENU, WPARAM(0), LPARAM(0));
                }
            } else if event == WM_LBUTTONUP {
                with_ctx(|ctx| {
                    if !ctx.visible || ctx.hidden_by_fullscreen {
                        show_bar(ctx.hwnd);
                        ctx.visible = true;
                        ctx.hidden_by_fullscreen = false;
                    }
                    ctx.ui.expanded = !ctx.ui.expanded;
                    if !ctx.ui.expanded {
                        ctx.ui.settings_open = false;
                        ctx.ui.audio_picker_open = false;
                    } else {
                        raise_topmost(ctx.hwnd);
                    }
                    ctx.ui.dirty = true;
                    sync_timers(ctx);
                });
            }
            LRESULT(0)
        }
        WM_APP_TRAY_MENU => {
            // CRITICAL: Drop APP_CTX borrow BEFORE TrackPopupMenu enters its blocking modal loop.
            let (lang, anchor_pt) = with_ctx(|ctx| {
                (
                    i18n::Lang::from_code(&ctx.ui.config.language),
                    ctx.pending_tray_pt.take(),
                )
            })
            .unwrap_or((i18n::Lang::En, None));
            let cmd = tray::show_context_menu(hwnd, lang, anchor_pt);
            if cmd != 0 {
                let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(cmd as usize), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = (wparam.0 & 0xFFFF) as u32;
            match cmd {
                CMD_TOGGLE_VISIBLE => {
                    with_ctx(|ctx| {
                        ctx.visible = !ctx.visible;
                        ctx.hidden_by_fullscreen = false;
                        if ctx.visible {
                            show_bar(ctx.hwnd);
                        } else {
                            let _ = ShowWindow(ctx.hwnd, SW_HIDE);
                        }
                        ctx.ui.dirty = true;
                        sync_timers(ctx);
                    });
                }
                CMD_OPEN_STUDIO => {
                    with_ctx(|ctx| {
                        if !ctx.visible || ctx.hidden_by_fullscreen {
                            show_bar(ctx.hwnd);
                            ctx.visible = true;
                            ctx.hidden_by_fullscreen = false;
                        }
                        ctx.ui.expanded = true;
                        ctx.ui.settings_open = true;
                        ctx.ui.audio_picker_open = false;
                        raise_topmost(ctx.hwnd);
                        ctx.ui.hardware = ctx.perf.profile(&ctx.ui.config);
                        ctx.ui.dirty = true;
                        sync_timers(ctx);
                    });
                }
                CMD_QUIT => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_ctx(|ctx| {
                ctx.pill_pressed = false;
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            with_ctx(|ctx| {
                extend_dwm_glass_frame(ctx.hwnd);
                reposition(ctx, ctx.dpi);
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as f32;
            if new_dpi >= 72.0 {
                with_ctx(|ctx| {
                    extend_dwm_glass_frame(ctx.hwnd);
                    reposition(ctx, new_dpi);
                });
            }
            LRESULT(0)
        }
        topbar::WM_APP_TOPBAR_CB => {
            // Shell AppBar notification (may arrive synchronously inside SHAppBarMessage):
            // never re-enter here, defer the re-layout.
            if wparam.0 as u32 == windows::Win32::UI::Shell::ABN_POSCHANGED {
                let _ = PostMessageW(hwnd, topbar::WM_APP_TOPBAR_RESEAT, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        topbar::WM_APP_TOPBAR_RESEAT => {
            with_ctx(|ctx| {
                if topbar::reseat() {
                    reposition(ctx, ctx.dpi);
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = windows::Win32::UI::WindowsAndMessaging::DeregisterShellHookWindow(hwnd);
            // Tray host gone (Explorer has every icon) and Windows' banners back on.
            with_ctx(|ctx| ctx.shell_ctrl.shutdown());
            topbar::release();
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let is_taskbar_created = with_ctx(|ctx| {
                if ctx.wm_taskbar_created != 0 && msg == ctx.wm_taskbar_created {
                    ctx.tray.re_add();
                    // A new Explorer knows no AppBar, and may announce itself before it keeps
                    // one: reserve the bar's strip again until the work area leaves it free.
                    ctx.appbar_checks = 30;
                    let _ = SetTimer(ctx.hwnd, TIMER_APPBAR_ID, 1_000, None);
                    true
                } else if ctx.wm_shellhook != 0 && msg == ctx.wm_shellhook {
                    if wparam.0 & 0x7FFF == HSHELL_LANGUAGE {
                        refresh_kbd(ctx, true);
                    }
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if is_taskbar_created {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

/// Top Bar keyboard language pill: the layout of the window in front (and, with `list`, the
/// installed layouts). Only while the pill is shown.
fn refresh_kbd(ctx: &mut AppContext, list: bool) {
    if !(ctx.ui.bar_mode && ctx.ui.config.show_kbd_lang) {
        return;
    }
    let layouts = (list || ctx.ui.kbd_layouts.is_empty()).then(crate::kbd_win::list);
    ctx.ui.set_kbd(crate::kbd_win::current(), layouts);
}

/// The exe path and computer name launch-at-sign-in was registered for.
fn autostart_identity() -> (String, String) {
    let exe = std::env::current_exe()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    (exe, std::env::var("COMPUTERNAME").unwrap_or_default())
}

/// Keeps launch-at-sign-in in step with the saved setting when the app folder was moved or
/// copied to another PC (portable data), and moves an old `Run`-key registration over to the
/// faster logon task. Registration runs on a background thread so startup never waits on it.
fn sync_autostart(cfg: &mut AppConfig) {
    let run_key = system::has_run_key_autostart();
    if run_key {
        cfg.start_with_windows = true;
    }
    if !cfg.start_with_windows {
        return;
    }
    let (path, host) = autostart_identity();
    let moved = run_key || cfg.autostart_path != path || cfg.autostart_host != host;
    if moved {
        cfg.autostart_path = path;
        cfg.autostart_host = host;
        let _ = config::save_config(cfg);
    }
    // Once per start: the setting is on, so a task that has gone missing is registered again.
    std::thread::spawn(move || {
        if moved || !system::has_logon_task() {
            let _ = system::set_start_with_windows(true);
        }
    });
}

/// Tells the user why there is no bar (the app has no console) and exits.
fn fail_to_start(cfg: &config::AppConfig, error: &str) -> ! {
    let lang = i18n::Lang::from_code(&cfg.language);
    let text = HSTRING::from(i18n::start_failed(lang, error));
    let title = HSTRING::from(i18n::tr(lang).app_name);
    unsafe {
        MessageBoxW(None, &text, &title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
    std::process::exit(1);
}

pub fn run() {
    let class_name = CLASS_NAME;

    // Enforce a strict single instance across all monitors & launch paths (portable, MSIX, Startup).
    // If another instance is already running, reveal/expand the existing Island and exit immediately.
    let Some(_single_instance) = SingleInstanceGuard::acquire_named(SINGLE_INSTANCE_MUTEX_NAME)
    else {
        unsafe {
            for class in [CLASS_NAME, OLD_CLASS_NAME] {
                if let Ok(existing) = FindWindowW(class, PCWSTR::null()) {
                    let _ = PostMessageW(existing, WM_APP_REVEAL, WPARAM(0), LPARAM(0));
                }
            }
        }
        return;
    };
    close_legacy_duplicate_windows(OLD_CLASS_NAME);

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = OleInitialize(None);
    }

    config::leave_old_folder();
    let mut initial_cfg = config::load_config();
    sync_autostart(&mut initial_cfg);
    let mut perf_state = PerfState::new(&initial_cfg);

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };

    unsafe {
        // MAKEINTRESOURCEW(1) intentionally passes integer resource ID 1 as a PCWSTR pointer
        #[allow(clippy::manual_dangling_ptr)]
        let app_icon = LoadIconW(hinstance, PCWSTR(1usize as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }

    let ex_style =
        WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            PCWSTR(w!("GlassTopBar").as_ptr()),
            WS_POPUP,
            0,
            0,
            CANVAS_W as i32,
            CANVAS_H as i32,
            None,
            None,
            hinstance,
            None,
        )
        .unwrap_or_else(|e| fail_to_start(&initial_cfg, &e.to_string()))
    };

    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d > 0 { d as f32 } else { 96.0 }
    };

    apply_ghost_mode(hwnd, initial_cfg.ghost_mode);
    extend_dwm_glass_frame(hwnd);
    unsafe {
        DragAcceptFiles(hwnd, true);
    }

    let bar_k = initial_cfg.bar_size.clamp(BAR_SIZE_MIN, BAR_SIZE_MAX);
    let (phys_w, phys_h, init_rect, actual_dpi) = position_window(hwnd, dpi, bar_k, true);
    let init_hz = perf::detect_monitor_refresh_hz_for_window(hwnd);
    if init_hz != perf_state.detected_refresh_hz {
        perf_state.detected_refresh_hz = init_hz;
        perf_state.update_from_config(&initial_cfg);
    }
    let hw_profile = perf_state.profile(&initial_cfg);
    let mut renderer = NativeRenderer::new(hwnd, phys_w, phys_h, actual_dpi)
        .unwrap_or_else(|e| fail_to_start(&initial_cfg, &e));

    // Register Raw Input mouse + keyboard sinks -> ultra-low-latency hover, Ctrl click-through & Caps/NumLock HUDs!
    unsafe {
        let rids = [
            RAWINPUTDEVICE {
                usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
                usUsage: 0x02,     // HID_USAGE_GENERIC_MOUSE
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
            RAWINPUTDEVICE {
                usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
                usUsage: 0x06,     // HID_USAGE_GENERIC_KEYBOARD
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
        ];
        let _ = RegisterRawInputDevices(&rids, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    }

    // Event-driven foreground hook (<1ms fullscreen auto-hide!)
    let fg_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };

    // Start background native services (NON-BLOCKING startup â€” zero duplicate sync Core Audio calls!)
    let hwnd_raw = hwnd.0 as isize;
    let media_ctrl =
        media::start_media_service(
            hwnd_raw,
            WM_APP_MEDIA,
            initial_cfg.web_browsing_mode,
            initial_cfg.find_covers,
            hidden_media_ids(&initial_cfg),
        );
    let lyrics_ctrl = lyrics::start_lyrics_service(hwnd_raw, WM_APP_LYRICS);
    let notif_ctrl = notifications::start_notification_service(
        hwnd_raw,
        WM_APP_NOTIFICATION,
        initial_cfg.show_notifications,
    );
    let sys_ctrl = system::start_system_monitor(
        hwnd_raw,
        WM_APP_STATS,
        initial_cfg.show_sys_stats,
        initial_cfg.show_battery,
        initial_cfg.show_privacy_dots,
    );
    let widgets_ctrl = crate::widgets_win::start(hwnd_raw, WM_APP_WIDGETS);
    let updater = crate::update::start(hwnd_raw, WM_APP_UPDATE, initial_cfg.check_updates);
    let shell_ctrl =
        crate::shell_win::start(hwnd_raw, WM_APP_SHELL, initial_cfg.show_notifications);
    let volume_latest = Arc::new(Mutex::new(VolumeState::default()));
    let audio_devices_latest = Arc::new(Mutex::new(Vec::<AudioDevice>::new()));
    audio::start_volume_monitor(
        hwnd_raw,
        WM_APP_VOLUME,
        WM_APP_AUDIO_DEVICES,
        volume_latest.clone(),
        audio_devices_latest.clone(),
    );

    let ui_state = UiState::new(initial_cfg.clone(), hw_profile);
    let wm_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    // Keyboard language changes (Alt+Shift, Win+Space, any app) for the Top Bar pill.
    let wm_shellhook = unsafe {
        if windows::Win32::UI::WindowsAndMessaging::RegisterShellHookWindow(hwnd).as_bool() {
            RegisterWindowMessageW(w!("SHELLHOOK"))
        } else {
            0
        }
    };
    system::watch_energy_saver(hwnd);
    let tray_icon = TrayIcon::new(hwnd, WM_APP_TRAY);

    unsafe {
        let _ = SetTimer(hwnd, TIMER_STARTUP_TRIM_ID, 3_000, None);
        // Gentle 45s idle working-set trim (reclaims transient WinHTTP TLS, WIC & UIA pages -> ~10-15 MB RAM!)
        let _ = SetTimer(hwnd, TIMER_RAM_TRIM_ID, 45_000, None);
    }

    let init_brightness = system::read_laptop_brightness();
    let spectrum = AudioSpectrum::start();
    let init_caps = unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 };
    let init_num = unsafe { (GetKeyState(VK_NUMLOCK.0 as i32) & 1) != 0 };

    APP_CTX.with(|cell| {
        let mut ctx = AppContext {
            hwnd,
            dpi: actual_dpi,
            win_rect: init_rect,
            cursor_near_bar: false,
            bar_only_since: None,
            ui: ui_state,
            perf: perf_state,
            media_ctrl,
            lyrics_ctrl,
            notif_ctrl,
            sys_ctrl,
            widgets_ctrl,
            updater,
            shell_ctrl,
            volume_latest,
            audio_devices_latest,
            spectrum,
            caps_lock_on: init_caps,
            num_lock_on: init_num,
            ctrl_held: false,
            on_bare_bar: false,
            has_laptop_lcd: init_brightness.is_some(),
            last_brightness: init_brightness,
            brightness_timer_on: false,
            last_device_hud_at: Instant::now() - std::time::Duration::from_secs(5),
            prev_bt_names: Vec::new(),
            pending_drag_out_path: None,
            pill_pressed: false,
            last_capsule_click: None,
            click_through: true,
            cursor_in_halo: false,
            island_hover: false,
            last_cursor_pt: None,
            last_hit_check: Instant::now() - std::time::Duration::from_secs(1),
            hit_check_at: None,
            last_raw_input_at: Instant::now() - std::time::Duration::from_secs(1),
            hover_guard_ms: 0,
            studio_timer_on: false,
            wm_taskbar_created,
            wm_shellhook,
            appbar_checks: 0,
            fullscreen_timer_on: false,
            clock_timer_on: false,
            clock_timer_fast: false,
            pending_gpu_trim: false,
            pending_manual_trim: false,
            idle_trimmed: false,
            raw_mouse_registered: true,
            last_tray_menu_at: Instant::now() - std::time::Duration::from_secs(5),
            pending_tray_pt: None,
            tray: tray_icon,
            visible: true,
            hidden_by_fullscreen: false,
        };
        refresh_monitor_hz(&mut ctx);
        refresh_kbd(&mut ctx, true);
        sync_timers(&mut ctx);
        *cell.borrow_mut() = Some(ctx);
    });

    // Initial render before showing so there is ZERO white flash!
    APP_CTX.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.ui.render(&mut renderer);
        }
    });
    set_click_through(hwnd, true);
    show_bar(hwnd);

    // Demand-driven 0%-idle-CPU / 240Hz-native GPU event loop!
    let mut renderer_opt = Some(renderer);
    let mut device_lost_retry_at: Option<Instant> = None;
    let frame_timer = HighResTimer::new();
    let mut last_frame = Instant::now();
    // When the running animation's next frame is due (its own rate, e.g. 20 Hz EQ bars): other
    // wake-ups (input, the present thread's "done") must not draw it sooner.
    let mut next_anim_at: Option<Instant> = None;
    let mut msg = MSG::default();

    'main_loop: loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                    break 'main_loop;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let mut wait_us: Option<u64> = None;
        // A frame waits for the display to take the last one (`NativeRenderer::frame_slot`).
        let mut frame_slot_wait: Option<HANDLE> = None;
        let mut drag_out_path: Option<String> = None;

        APP_CTX.with(|cell| {
            if let Some(ctx) = cell.borrow_mut().as_mut() {
                if let Some(p) = ctx.pending_drag_out_path.take() {
                    drag_out_path = Some(p);
                }
                if ctx.pending_gpu_trim {
                    ctx.pending_gpu_trim = false;
                    let manual = ctx.pending_manual_trim;
                    ctx.pending_manual_trim = false;
                    if let Some(renderer) = renderer_opt.as_mut() {
                        if ctx.ui.media.is_playing && !manual {
                            // Playing music/lyrics: drop only transient WIC decoder (0ms, zero stutter!)
                            renderer.trim_transient_caches();
                        } else {
                            renderer.trim_gpu_memory();
                            perf::trim_process_working_set();
                            if !manual {
                                ctx.idle_trimmed = true;
                            }
                        }
                    } else if manual || !ctx.ui.media.is_playing {
                        perf::trim_process_working_set();
                    }
                    ctx.ui.hardware.app_ram_mb = perf::read_app_ram_mb();
                    if manual {
                        ctx.ui.dirty = true;
                    }
                }

                if ctx.hit_check_at.is_some_and(|t| Instant::now() >= t) {
                    ctx.hit_check_at = None;
                    evaluate_hover_from_cursor(ctx, false);
                }

                let scale = (ctx.dpi / 96.0).max(1.0);
                // Top Bar mode stretches the window to the monitor width: size from the real rect.
                let target_pw = if topbar::layout().is_some() {
                    (ctx.win_rect.right - ctx.win_rect.left).max(1) as u32
                } else {
                    (CANVAS_W * scale).round() as u32
                };
                let target_ph = (CANVAS_H * scale).round() as u32;
                let needs_rebuild = renderer_opt.as_ref().is_none_or(|r| r.device_lost);
                if needs_rebuild
                    && device_lost_retry_at.is_none_or(|retry_at| Instant::now() >= retry_at)
                {
                    // Drop the old renderer FIRST so DesktopWindowTarget / IDCompositionTarget
                    // cleanly detaches from `hwnd` before NativeRenderer::new binds a new target.
                    drop(renderer_opt.take());
                    match NativeRenderer::new(hwnd, target_pw, target_ph, ctx.dpi) {
                        Ok(rebuilt) => {
                            renderer_opt = Some(rebuilt);
                            device_lost_retry_at = None;
                            ctx.ui.art = None;
                            ctx.ui.art_id = 0;
                            ctx.ui.media_icon = None;
                            ctx.ui.media_icon_for = (String::new(), 0);
                            ctx.ui.dirty = true;
                        }
                        Err(_) => {
                            device_lost_retry_at =
                                Some(Instant::now() + std::time::Duration::from_millis(500));
                        }
                    }
                }
                let Some(renderer) = renderer_opt.as_mut() else {
                    wait_us = Some(500_000);
                    return;
                };
                renderer.resize(target_pw, target_ph, ctx.dpi);
                // The bar's size changed in Settings: drawn at once, its strip reserved again
                // once the slider is let go.
                if let Some(l) = topbar::layout() {
                    let k = ctx.ui.bar_size();
                    let dragging = ctx.ui.bar_size_dragging();
                    if l.k != k || (!dragging && topbar::reserved_k() != Some(k)) {
                        let (_, _, rect, _) = position_window(ctx.hwnd, ctx.dpi, k, !dragging);
                        ctx.win_rect = rect;
                        ctx.ui.dirty = true;
                    }
                }
                let bar_spec = topbar::layout().map(|l| BarSpec {
                    x: l.bar_x,
                    y: l.bar_y,
                    w: l.bar_w,
                    h: l.bar_h,
                    r: l.bar_h * 0.5,
                    island_dx: l.offset_x,
                    preset: ctx.ui.config.glass_preset.clone(),
                    glass_alpha: ctx.ui.config.glass_opacity,
                    specular: ctx.ui.config.specular_intensity,
                    shadow: ctx.ui.config.shadow_intensity,
                });
                if ctx.ui.bar_mode != bar_spec.is_some() {
                    ctx.ui.bar_mode = bar_spec.is_some();
                    ctx.ui.dirty = true;
                    sync_timers(ctx);
                }
                ctx.widgets_ctrl.set_active(ctx.ui.bar_mode && ctx.ui.on_screen);
                ctx.ui.bar_rect = topbar::layout().map(|l| RectF {
                    x: l.bar_x - l.offset_x,
                    y: l.bar_y,
                    w: l.bar_w,
                    h: l.bar_h,
                });
                ctx.ui.bar_edges = topbar::layout().map(|l| RectF {
                    x: -l.offset_x,
                    y: l.bar_y - topbar::MARGIN_TOP * l.k,
                    w: l.bar_w + topbar::MARGIN_X * l.k * 2.0,
                    h: l.bar_h + (topbar::MARGIN_TOP + topbar::MARGIN_BOTTOM) * l.k,
                });
                renderer.set_bar(bar_spec);

                let animating = ctx.ui.is_animating();
                let deadline_due = ctx
                    .ui
                    .next_deadline_us()
                    .map(|us| us <= 1_500)
                    .unwrap_or(false);

                let anim_due = animating
                    && next_anim_at.is_none_or(|t| {
                        Instant::now() + std::time::Duration::from_micros(500) >= t
                    });

                if anim_due || ctx.ui.dirty || ctx.ui.bar_dirty || deadline_due {
                    let now = Instant::now();
                    // When waking from static kernel sleep (`!animating`), start frame 0 with a crisp
                    // 120Hz `dt` instead of a clamped 50ms jump so lyric transitions NEVER skip their opening frames!
                    let dt = if animating {
                        now.duration_since(last_frame)
                            .as_secs_f32()
                            .clamp(0.001, 0.033)
                    } else {
                        1.0 / 120.0
                    };
                    last_frame = now;

                    let want_spec = ctx.ui.wants_live_spectrum();
                    ctx.spectrum.set_active(want_spec);
                    if want_spec {
                        let (bands, beat) = ctx.spectrum.read();
                        ctx.ui.spectrum_bands = bands;
                        ctx.ui.spectrum_beat = beat;
                    } else {
                        ctx.ui.spectrum_bands = [0.0; 5];
                        ctx.ui.spectrum_beat = 0.0;
                    }

                    let prev_cap = ctx.ui.capsule_rect;
                    let effects = ctx.ui.tick(dt);
                    apply_effects(ctx, effects);
                    if std::mem::take(&mut ctx.ui.rehover) {
                        evaluate_hover_from_cursor(ctx, true);
                    }
                    let want_sys = ctx.ui.wants_live_sys_stats();
                    if ctx.sys_ctrl.active_flag.swap(want_sys, Ordering::Relaxed) != want_sys
                        && want_sys
                    {
                        ctx.ui.hardware.app_ram_mb = perf::read_app_ram_mb();
                        ctx.sys_ctrl.trigger_refresh();
                    }

                    // Re-verify click-through if the capsule resized under a stationary cursor
                    let cur_cap = ctx.ui.capsule_rect;
                    let cap_moved = (cur_cap.x - prev_cap.x).abs() > 0.5
                        || (cur_cap.y - prev_cap.y).abs() > 0.5
                        || (cur_cap.w - prev_cap.w).abs() > 0.5
                        || (cur_cap.h - prev_cap.h).abs() > 0.5;
                    if cap_moved && ctx.cursor_in_halo {
                        evaluate_hover_from_cursor(ctx, true);
                    }

                    // The last frame is still on its way out (GPU busy): draw this one when the
                    // present thread wakes the window; input keeps flowing meanwhile.
                    // Frames last a whole number of display refreshes.
                    let refresh_hz = ctx.perf.detected_refresh_hz.clamp(30, 500);
                    let target_hz =
                        perf::resolve_fps_target(refresh_hz, ctx.ui.config.target_fps);
                    let per_frame = perf::refreshes_per_frame(refresh_hz, target_hz);
                    // A present waits for 4 at most: the frame timer does the rest.
                    let interval = per_frame.min(4);
                    renderer.set_present_interval(interval, refresh_hz);
                    let mut rendered = false;
                    let wants =
                        animating || (ctx.ui.on_screen && (ctx.ui.dirty || ctx.ui.bar_dirty));
                    if wants && !renderer.present_busy() && renderer.frame_slot() {
                        // The clock and the readings alone don't end an idle stretch.
                        if animating || ctx.ui.dirty {
                            ctx.idle_trimmed = false;
                        }
                        crate::notifications::set_icon_dpi(ctx.dpi as u32);
                        // Before the new frame keeps the present thread busy: where presenting
                        // waits for the display, the call below finds it busy every time.
                        renderer.pump_panel();
                        ctx.ui.render(renderer);
                        rendered = true;
                    }
                    // Still to draw (or animating on): sleep until the display takes the frame.
                    if wants {
                        frame_slot_wait = renderer.frame_wait_handle();
                    }

                    // Schedule next wake: continuous animation budget OR single one-shot deadline sleep!
                    if ctx.ui.is_animating() {
                        // A whole number of refreshes (at least the present interval).
                        let period_us = 1_000_000 / refresh_hz as u64;
                        let frame_hz = refresh_hz / per_frame;
                        let frames = ((ctx.ui.desired_frame_us(frame_hz) + period_us / 2)
                            / period_us)
                            .max(per_frame as u64);
                        let frame_budget_us = frames * period_us - period_us / 2;
                        if rendered {
                            // At the display's own rate: the next frame as soon as the display
                            // takes this one. Slower ones (EQ bars) on the refresh clock.
                            next_anim_at = if frames <= interval as u64 {
                                None
                            } else {
                                Some(perf::next_frame_wake(frames, interval as u64, refresh_hz).unwrap_or(
                                    now + std::time::Duration::from_micros(frame_budget_us),
                                ))
                            };
                        }
                        let frame_sleep = next_anim_at
                            .map_or(frame_budget_us, |t| {
                                t.saturating_duration_since(Instant::now()).as_micros() as u64
                            })
                            .max(1000);
                        wait_us = Some(match ctx.ui.next_deadline_us() {
                            Some(d) => frame_sleep.min(d),
                            None => frame_sleep,
                        });
                    } else if let Some(deadline_sleep) = ctx.ui.deadline_sleep_us() {
                        wait_us = Some(deadline_sleep);
                    }
                } else if animating {
                    // Woken before the animation's next frame (input, the present thread): sleep
                    // the rest of the frame.
                    let left = next_anim_at.map_or(0, |t| {
                        t.saturating_duration_since(Instant::now()).as_micros() as u64
                    });
                    wait_us = Some(match ctx.ui.next_deadline_us() {
                        Some(d) => left.min(d),
                        None => left,
                    });
                } else if let Some(deadline_sleep) = ctx.ui.deadline_sleep_us() {
                    // Static deadline pending (e.g. Volume HUD or Notification banner):
                    // 0 GPU redraws! Just sleep in kernel until the exact deadline expires!
                    ctx.spectrum.set_active(false);
                    wait_us = Some(deadline_sleep);
                } else {
                    ctx.spectrum.set_active(false);
                }
                // The popup blur follows the frames the GPU has finished drawing.
                if renderer_opt.as_mut().is_some_and(|r| r.pump_panel()) {
                    wait_us = Some(wait_us.map_or(2_000, |w| w.min(2_000)));
                }
                // Grow the window for what was just drawn below the Top Bar, or wake to cut it
                // down once nothing has been there (nor the pointer near) for a moment.
                if let Some(us) = fit_window_height(ctx, Instant::now()) {
                    wait_us = Some(wait_us.map_or(us, |w| w.min(us)));
                }
                if let Some(t) = ctx.hit_check_at {
                    let us = (t.saturating_duration_since(Instant::now()).as_micros() as u64).max(500);
                    wait_us = Some(wait_us.map_or(us, |w| w.min(us)));
                }
            }
        });

        if let Some(path) = drag_out_path {
            unsafe {
                let _ = ReleaseCapture();
            }
            let _ = system::start_file_drag_out(&path);
        }

        unsafe {
            // Also wake when the display takes the last frame, if one is waiting to be drawn.
            let slot = frame_slot_wait;
            let mut handles: Vec<HANDLE> = Vec::with_capacity(2);
            let mut timeout = INFINITE;
            let wait = match wait_us {
                // ZERO CPU USAGE: block completely in kernel until a Win32 / Raw Input message arrives!
                None => true,
                Some(us) if us >= 500 => {
                    match frame_timer.raw_handle().filter(|_| frame_timer.arm_us(us)) {
                        Some(h) => handles.push(h),
                        None => timeout = (us / 1000).clamp(1, u32::MAX as u64) as u32,
                    }
                    true
                }
                _ => false,
            };
            if wait {
                if let Some(h) = slot {
                    handles.push(h);
                }
                let r = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if slot.is_some() && r.0 == WAIT_OBJECT_0.0 + handles.len() as u32 - 1 {
                    if let Some(r) = renderer_opt.as_mut() {
                        r.take_frame_signal();
                    }
                }
                match wait_us {
                    None => last_frame = Instant::now(),
                    Some(us) if us > 50_000 => last_frame = Instant::now(),
                    _ => {}
                }
            }
        }
    }

    if !fg_hook.is_invalid() {
        unsafe {
            let _ = UnhookWinEvent(fg_hook);
        }
    }
    topbar::release();
    APP_CTX.with(|cell| {
        *cell.borrow_mut() = None;
    });
    unsafe {
        OleUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_mutex_blocks_second_acquire_until_dropped() {
        let name = w!("Local\\GlassTopBar_Test_SingleInstance_Mutex_Unit");
        let first = SingleInstanceGuard::acquire_named(name);
        assert!(first.is_some(), "first instance must acquire mutex");
        let second = SingleInstanceGuard::acquire_named(name);
        assert!(
            second.is_none(),
            "second concurrent instance must be rejected"
        );
        drop(first);
        let after_drop = SingleInstanceGuard::acquire_named(name);
        assert!(
            after_drop.is_some(),
            "mutex must be re-acquirable after first instance exits"
        );
    }

    fn win(id: isize, exe: &str) -> (HWND, String) {
        (HWND(id as *mut _), exe.to_string())
    }

    #[test]
    fn the_bar_goes_above_ordinary_and_unlisted_topmost_windows() {
        assert_eq!(seat(&[], 0, None), HWND_TOPMOST);
        let others = [win(1, "game.exe"), win(2, "explorer.exe")];
        assert_eq!(seat(&others, 0, Some(&win(3, "chrome.exe"))), HWND_TOPMOST);
    }

    #[test]
    fn the_bar_stays_below_the_capture_overlay_and_antivirus_alerts() {
        for exe in ["snippingtool.exe", "avpui.exe", "ksdeui.exe"] {
            assert_eq!(seat(&[win(1, exe), win(2, "game.exe")], 0, None), win(1, "").0, "{exe}");
        }
        // Below the lowest of them, wherever it lies.
        let mixed = [win(1, "avpui.exe"), win(2, "game.exe"), win(3, "snippingtool.exe"), win(4, "x.exe")];
        assert_eq!(seat(&mixed, 0, None), win(3, "").0);
    }

    #[test]
    fn the_bar_stays_below_the_click_through_overlays_on_top() {
        let windows = [win(1, "cursor.exe"), win(2, "fps.exe"), win(3, "game.exe")];
        assert_eq!(seat(&windows, 1, None), win(1, "").0);
        assert_eq!(seat(&windows, 2, None), win(2, "").0);
        // Whichever lies lower: the last overlay or the capture screen.
        let capture = [win(1, "cursor.exe"), win(2, "game.exe"), win(3, "snippingtool.exe")];
        assert_eq!(seat(&capture, 1, None), win(3, "").0);
        assert_eq!(seat(&[win(1, "snippingtool.exe"), win(2, "cursor.exe")], 2, None), win(2, "").0);
    }

    #[test]
    fn only_the_antivirus_window_in_front_covers_the_bar_when_it_is_an_ordinary_one() {
        assert_eq!(seat(&[], 0, Some(&win(5, "avpui.exe"))), win(5, "").0);
        assert_eq!(seat(&[win(1, "snippingtool.exe")], 0, Some(&win(5, "avpui.exe"))), win(5, "").0);
        // Snipping Tool's editor and Task Manager are ordinary app windows.
        for exe in ["snippingtool.exe", "taskmgr.exe"] {
            assert_eq!(seat(&[], 0, Some(&win(5, exe))), HWND_TOPMOST, "{exe}");
        }
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn shown_and_placed_even_when_windows_refuses_the_seat() {
        unsafe {
            let window = || {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("Static"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            let closed = window();
            DestroyWindow(closed).unwrap();
            let bar = window();
            let want = RECT { left: -90, top: -80, right: -70, bottom: -50 };
            place_below(bar, closed, want, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let mut got = RECT::default();
            GetWindowRect(bar, &mut got).unwrap();
            let shown = IsWindowVisible(bar).as_bool();
            DestroyWindow(bar).unwrap();
            assert!(shown);
            assert_eq!(got, want);
        }
    }
}
