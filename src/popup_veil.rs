// GlassTopBar: an app's own message popup kept out of sight while the bar shows the message.
//
// The popup is made see-through and click-through the moment it appears, not hidden: it can
// still be read and clicked through UI Automation, and the app still takes it down itself. It
// stays that way for the app's next message, which comes into the same window.
//
// Every such popup carries a mark, so it can be given back by this app, by its watchdog after a
// crash, or by the next start.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

/// On a popup out of sight: whose doing it is and what it was like (`mark`).
const MARK: PCWSTR = w!("GlassTopBarUnseen");
/// The dock's mark for the same thing: that popup is left alone.
const DOCK_MARK: PCWSTR = w!("TaskbarDockUnseen");

/// The bar is on screen and shows notifications.
static ON: AtomicBool = AtomicBool::new(false);

pub fn set_on(on: bool) {
    if ON.swap(on, Ordering::AcqRel) && !on {
        give_back_all(unsafe { GetCurrentProcessId() });
    }
}

pub fn is_on() -> bool {
    ON.load(Ordering::Acquire)
}

/// A window over the others in a corner at the right of its screen, not the one worked in.
pub fn looks_like_message(hwnd: HWND) -> bool {
    let mut at = RECT::default();
    let mut screen = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        GetAncestor(hwnd, GA_ROOT) == hwnd
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
            && GetForegroundWindow() != hwnd
            && GetWindowRect(hwnd, &mut at).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool()
            && in_place(at, screen.rcMonitor, GetDpiForWindow(hwnd).max(96) as i32)
    }
}

/// Zalo's popup gets a little wider with every message, until it reaches far beyond the
/// screen: its width says nothing.
fn in_place(at: RECT, screen: RECT, dpi: i32) -> bool {
    let px = |dip: i32| dip * dpi / 96;
    at.left >= (screen.left + screen.right) / 2
        && at.right - at.left >= px(120)
        && at.right >= screen.right - px(40)
        && (px(40)..=px(340)).contains(&(at.bottom - at.top))
        && ((at.bottom - screen.bottom).abs() <= px(110) || (at.top - screen.top).abs() <= px(60))
}

/// Whether the names of a popup's controls (not its text) are those of an incoming call: that
/// one is answered in the popup.
pub fn is_call(controls: &[String]) -> bool {
    const WORDS: [&str; 9] =
        ["nghe", "từ chối", "chấp nhận", "answer", "decline", "accept", "reject", "cuộc gọi đến", "incoming call"];
    controls.iter().any(|c| {
        let c = c.trim().to_lowercase();
        WORDS.iter().any(|w| c.starts_with(w))
    })
}

/// Setting a style or reading waits for the window's app, however long that is busy: asked first.
pub fn answers(hwnd: HWND) -> bool {
    unsafe {
        SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 300, None).0 != 0
    }
}

/// The mark: the process it is from, and whether the popup had layers before.
fn mark(owner: u32, layered: bool) -> isize {
    (owner as isize) << 1 | layered as isize
}

/// Out of sight at once. Does nothing if it is so already, or the dock has done it.
pub fn hide(hwnd: HWND) {
    unsafe {
        if !GetPropW(hwnd, DOCK_MARK).is_invalid() {
            return;
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let old = GetPropW(hwnd, MARK).0 as isize;
        let mut alpha = 255u8;
        let known = GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None).is_ok();
        // Not by the mark alone: an app may set its window up anew.
        if old != 0 && known && alpha == 0 && style as u32 & WS_EX_TRANSPARENT.0 != 0 {
            return;
        }
        if !answers(hwnd) {
            return;
        }
        let layered = if old != 0 { old & 1 != 0 } else { style as u32 & WS_EX_LAYERED.0 != 0 };
        // The mark first: from here on it can be given back whatever happens to this app.
        if SetPropW(hwnd, MARK, HANDLE(mark(GetCurrentProcessId(), layered) as *mut _)).is_err() {
            return;
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, style | (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 as i32);
        if SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA).is_err() {
            // It draws its layers itself.
            SetWindowLongW(hwnd, GWL_EXSTYLE, style);
            let _ = RemovePropW(hwnd, MARK);
        }
    }
}

/// The popup as its app made it, if it is out of sight because of this app.
pub fn give_back(hwnd: HWND) {
    unsafe {
        let old = GetPropW(hwnd, MARK).0 as isize;
        if old == 0 {
            return;
        }
        if GetPropW(hwnd, DOCK_MARK).is_invalid() {
            // In sight first, which doesn't wait for its app.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            if !answers(hwnd) {
                return;
            }
            let ours = if old & 1 != 0 { WS_EX_TRANSPARENT } else { WS_EX_LAYERED | WS_EX_TRANSPARENT };
            SetWindowLongW(hwnd, GWL_EXSTYLE, GetWindowLongW(hwnd, GWL_EXSTYLE) & !(ours.0 as i32));
        }
        let _ = RemovePropW(hwnd, MARK);
    }
}

/// Gives back every popup the process `owner` put out of sight, or anyone's with 0.
pub fn give_back_all(owner: u32) {
    unsafe extern "system" fn each(hwnd: HWND, owner: LPARAM) -> BOOL {
        let old = GetPropW(hwnd, MARK).0 as isize;
        if owner.0 == 0 || old >> 1 == owner.0 {
            give_back(hwnd);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(owner as isize));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// `ON` belongs to the whole process.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    const SCREEN: RECT = RECT { left: 0, top: 0, right: 3200, bottom: 2000 };

    fn at(left: i32, top: i32, w: i32, h: i32) -> RECT {
        RECT { left, top, right: left + w, bottom: top + h }
    }

    #[test]
    fn knows_a_popup_by_its_corner_however_wide_it_has_grown() {
        for w in [640, 805, 1200, 2000] {
            assert!(in_place(at(2540, 1740, w, 200), SCREEN, 192), "{w} px wide");
        }
        assert!(in_place(at(2540, 40, 640, 200), SCREEN, 192), "at the top");
        assert!(!in_place(at(800, 1740, 2400, 200), SCREEN, 192), "reaches over the left half");
        assert!(!in_place(at(1700, 1740, 640, 200), SCREEN, 192), "not at the right edge");
        assert!(!in_place(at(2540, 900, 640, 200), SCREEN, 192), "half way up");
        assert!(!in_place(at(2540, 1000, 640, 900), SCREEN, 192), "a tall window");
        assert!(!in_place(at(3000, 1900, 180, 80), SCREEN, 192), "a small tip");
    }

    #[test]
    fn tells_a_call_from_a_message() {
        let c = |names: &[&str]| is_call(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(c(&["", " Từ chối ", "Nghe"]));
        assert!(c(&["Decline"]));
        assert!(!c(&["", "Zalo", "Close"]));
        assert!(!c(&[]));
    }

    unsafe extern "system" fn plain(
        h: HWND,
        m: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    /// A window like Zalo's popup, not shown yet.
    fn popup() -> HWND {
        unsafe {
            let class = w!("Chrome_WidgetWin_1");
            let wc = WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            CreateWindowExW(ex, class, w!("Zalo"), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap()
        }
    }

    /// Shows it in the corner of the main screen, `wider` than usual, as Zalo does.
    fn show(h: HWND, wider: i32) {
        unsafe {
            let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let dpi = GetDpiForWindow(h).max(96) as i32;
            let px = |n: i32| n * dpi / 96;
            SetWindowPos(h, HWND_TOPMOST, sw - px(330), sh - px(150), px(320 + wider), px(100), SWP_NOACTIVATE | SWP_SHOWWINDOW)
                .unwrap();
        }
    }

    fn style(h: HWND) -> u32 {
        unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 }
    }

    fn alpha(h: HWND) -> Option<u8> {
        let mut a = 0u8;
        unsafe { GetLayeredWindowAttributes(h, None, Some(&mut a), None).ok().map(|_| a) }
    }

    fn unseen(h: HWND) -> bool {
        alpha(h) == Some(0) && style(h) & WS_EX_TRANSPARENT.0 != 0
    }

    #[test]
    fn many_in_a_row_are_never_seen_however_wide_they_grow() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let h = popup();
        let before = style(h);
        set_on(true);
        for n in 0..12 {
            show(h, 40 * n);
            crate::shell_win::zalo_window_shown(h);
            assert!(unseen(h), "message {n}");
            assert!(unsafe { IsWindowVisible(h).as_bool() }, "it can still be read");
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            assert!(unseen(h), "ready for the next message");
        }
        set_on(false);
        assert_eq!(style(h), before, "given back when the bar shows no messages");
        show(h, 0);
        crate::shell_win::zalo_window_shown(h);
        assert!(!unseen(h), "left alone then");
        unsafe {
            let _ = DestroyWindow(h);
        }
    }

    /// Zalo stops answering for some seconds while its main window opens or is minimized.
    #[test]
    fn a_popup_of_an_app_that_is_only_busy_stays_out_of_sight() {
        use std::time::{Duration, Instant};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        const BUSY: Duration = Duration::from_secs(4);
        let (ready, window) = std::sync::mpsc::channel();
        let app = std::thread::spawn(move || unsafe {
            let h = popup();
            show(h, 0);
            hide(h);
            ready.send(h.0 as isize).unwrap();
            std::thread::sleep(BUSY);
            let mut msg = MSG::default();
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = DestroyWindow(h);
        });
        let h = HWND(window.recv().unwrap() as *mut _);
        let begun = Instant::now();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        set_on(true);
        crate::shell_win::start_reading_here();
        crate::shell_win::zalo_window_shown(h);
        let (mut seen, mut longest) = (None, Duration::ZERO);
        while seen.is_none() && begun.elapsed() < Duration::from_millis(6500) {
            let turn = Instant::now();
            crate::shell_win::zalo_read_due();
            longest = longest.max(turn.elapsed());
            seen = (!unseen(h)).then(|| begun.elapsed());
            std::thread::sleep(Duration::from_millis(50));
        }
        set_on(false);
        app.join().unwrap();
        // This one says nothing, so it is given back, but only once it could have been read.
        let seen = seen.expect("given back in the end");
        assert!(seen > BUSY + Duration::from_millis(400), "seen after {seen:?}");
        // The same thread answers for the tray icons.
        assert!(longest < Duration::from_millis(900), "held up for {longest:?}");
    }

    #[test]
    fn leaves_the_docks_popup_alone() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let h = popup();
        set_on(true);
        unsafe {
            SetPropW(h, DOCK_MARK, HANDLE(7 as *mut _)).unwrap();
            let before = style(h);
            hide(h);
            assert_eq!(style(h), before);
            // Marked by the dock after this app got to it: only the mark here goes.
            let _ = RemovePropW(h, DOCK_MARK);
            hide(h);
            assert!(unseen(h));
            SetPropW(h, DOCK_MARK, HANDLE(7 as *mut _)).unwrap();
            give_back(h);
            assert!(unseen(h));
            assert!(GetPropW(h, MARK).is_invalid());
            let _ = RemovePropW(h, DOCK_MARK);
            set_on(false);
            let _ = DestroyWindow(h);
        }
    }

    #[test]
    fn gives_back_what_a_crashed_run_left_and_keeps_a_popups_own_layers() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let h = popup();
        let me = unsafe { GetCurrentProcessId() };
        unsafe {
            SetWindowLongW(h, GWL_EXSTYLE, (style(h) | WS_EX_LAYERED.0) as i32);
            SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA).unwrap();
        }
        let before = style(h);
        hide(h);
        assert!(unseen(h));
        give_back_all(me + 1);
        assert!(unseen(h), "another run's");
        give_back_all(me);
        assert_eq!((style(h), alpha(h)), (before, Some(255)));
        hide(h);
        give_back_all(0);
        assert!(!unseen(h));
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}
