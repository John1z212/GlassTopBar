use crate::i18n::{self, Lang};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics,
    GetWindowLongW, LoadIconW, LoadImageW, PostMessageW, SetForegroundWindow, SetWindowLongW,
    TrackPopupMenu, GWL_EXSTYLE, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MF_SEPARATOR,
    MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL, WS_EX_NOACTIVATE,
};

pub const CMD_TOGGLE_VISIBLE: u32 = 1001;
pub const CMD_OPEN_STUDIO: u32 = 1002;
pub const CMD_QUIT: u32 = 1004;

static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Shows the system tray context menu OUTSIDE any `APP_CTX` RefCell borrow and returns the
/// selected command ID (`0` if dismissed).
///
/// Temporarily strips `WS_EX_NOACTIVATE` before `SetForegroundWindow(hwnd)` so Windows 11's
/// System Tray Overflow XAML flyout never steals focus back and cancels `TrackPopupMenu`.
pub fn show_context_menu(hwnd: HWND, lang: Lang, anchor: Option<POINT>) -> u32 {
    if MENU_OPEN.swap(true, Ordering::AcqRel) {
        return 0;
    }
    let s = i18n::tr(lang);
    let to_w = |txt: &str| -> Vec<u16> { txt.encode_utf16().chain(std::iter::once(0)).collect() };
    let w_toggle = to_w(s.tray_toggle);
    let w_studio = to_w(s.tray_studio);
    let w_quit = to_w(s.tray_quit);
    let mut selected_cmd: u32 = 0;
    unsafe {
        if let Ok(menu) = CreatePopupMenu() {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE_VISIBLE as usize,
                PCWSTR(w_toggle.as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_OPEN_STUDIO as usize,
                PCWSTR(w_studio.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, PCWSTR(w_quit.as_ptr()));

            let pt = anchor.unwrap_or_else(|| {
                let mut cur = POINT::default();
                let _ = GetCursorPos(&mut cur);
                cur
            });

            let prev_ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let stripped_noactivate = (prev_ex & (WS_EX_NOACTIVATE.0 as i32)) != 0;
            if stripped_noactivate {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, prev_ex & !(WS_EX_NOACTIVATE.0 as i32));
            }

            let _ = SetForegroundWindow(hwnd);
            let res = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            );
            if res.0 > 0 {
                selected_cmd = res.0 as u32;
            }

            if stripped_noactivate {
                let cur_ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, cur_ex | (WS_EX_NOACTIVATE.0 as i32));
            }
            // Microsoft KB135788: force task switch / clean dismiss on next tray interaction
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
        }
    }
    MENU_OPEN.store(false, Ordering::Release);
    selected_cmd
}

pub struct TrayIcon {
    hwnd: HWND,
    callback_msg: u32,
    hicon: HICON,
    owns_icon: bool,
    added: bool,
}

/// Loads the tray icon directly from Win32 PE resource ID 1 (embedded by build.rs),
/// eliminating a duplicate 74 KB `include_bytes!("../icons/icon.ico")` copy in the binary!
fn load_resource_icon() -> (HICON, bool) {
    unsafe {
        if let Ok(hinst) = GetModuleHandleW(None) {
            let cx = GetSystemMetrics(SM_CXSMICON).max(16);
            let cy = GetSystemMetrics(SM_CYSMICON).max(16);
            // MAKEINTRESOURCEW(1) intentionally passes integer resource ID 1 as a PCWSTR pointer
            #[allow(clippy::manual_dangling_ptr)]
            if let Ok(handle) = LoadImageW(
                hinst,
                PCWSTR(1usize as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            ) {
                let hicon = HICON(handle.0);
                if !hicon.is_invalid() {
                    return (hicon, true);
                }
            }
        }
        let fallback = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        (fallback, false)
    }
}

impl TrayIcon {
    pub fn new(hwnd: HWND, callback_msg: u32) -> Self {
        let (hicon, owns_icon) = load_resource_icon();
        let mut tray = Self {
            hwnd,
            callback_msg,
            hicon,
            owns_icon,
            added: false,
        };
        tray.re_add();
        tray
    }

    pub fn re_add(&mut self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: self.callback_msg,
            hIcon: self.hicon,
            ..Default::default()
        };
        let tip = "GlassTopBar";
        for (i, ch) in tip.encode_utf16().take(127).enumerate() {
            nid.szTip[i] = ch;
        }
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if self.owns_icon && !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}
