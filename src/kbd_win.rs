//! Keyboard input languages for the Top Bar pill: the layouts the user installed, the one the
//! window in front types with, and switching it (what the Windows input indicator does).

use crate::widgets::KbdLayout;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES, LOCALE_SISO639LANGNAME2,
    LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    RRF_RT_REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
    TF_INPUTPROCESSORPROFILE, TF_IPP_FLAG_ENABLED, TF_PROFILETYPE_INPUTPROCESSOR,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW, GUITHREADINFO,
    WM_INPUTLANGCHANGEREQUEST,
};

const LAYOUTS_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";

/// The window that takes the keys: the focused control of the window in front. (A Store app's
/// frame belongs to another process than its content, which is what types.)
fn typing_window() -> HWND {
    unsafe {
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gti).is_ok() && !gti.hwndFocus.0.is_null() {
            gti.hwndFocus
        } else {
            GetForegroundWindow()
        }
    }
}

/// The layout the window in front types with (0 = unknown).
pub fn current() -> isize {
    unsafe {
        let w = typing_window();
        let tid = if w.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(w, None)
        };
        GetKeyboardLayout(tid).0 as isize
    }
}

/// Every input language / layout the user installed, in the Windows order.
pub fn list() -> Vec<KbdLayout> {
    unsafe {
        let n = GetKeyboardLayoutList(None).max(0) as usize;
        let mut v = vec![HKL::default(); n];
        let got = GetKeyboardLayoutList(Some(&mut v)).max(0) as usize;
        v.truncate(got);
        // Text services (Vietnamese Telex, Pinyin, ...) are named like Windows names them.
        let tsf: Option<ITfInputProcessorProfiles> =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).ok();
        v.into_iter().map(|h| describe(h.0 as isize, tsf.as_ref())).collect()
    }
}

/// Switches the window in front to `id` (it applies it and Windows tells everyone).
pub fn activate(id: isize) {
    unsafe {
        let w = typing_window();
        if !w.0.is_null() {
            let _ = PostMessageW(w, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(id));
        }
    }
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn locale_info(name: &[u16], kind: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(PCWSTR(name.as_ptr()), kind, Some(&mut buf)) };
    if n <= 0 {
        return String::new();
    }
    wide_to_string(&buf)
}

fn describe(id: isize, tsf: Option<&ITfInputProcessorProfiles>) -> KbdLayout {
    let lang_id = (id as usize & 0xFFFF) as u32;
    let mut name = [0u16; 86];
    let n = unsafe { LCIDToLocaleName(lang_id, Some(&mut name), LOCALE_ALLOW_NEUTRAL_NAMES) };
    let (abbr, lang) = if n > 0 {
        (
            locale_info(&name, LOCALE_SISO639LANGNAME2).to_uppercase(),
            locale_info(&name, LOCALE_SLOCALIZEDDISPLAYNAME),
        )
    } else {
        (String::new(), String::new())
    };
    let layout = tsf
        .and_then(|t| text_service_name(t, lang_id as u16))
        .or_else(|| klid(id).map(|k| layout_name(&k)))
        .unwrap_or_default();
    KbdLayout {
        id,
        abbr: if abbr.is_empty() { format!("{lang_id:04X}") } else { abbr },
        lang,
        layout,
    }
}

/// The enabled text service (IME) of a language, by its display name ("Vietnamese Telex").
fn text_service_name(tsf: &ITfInputProcessorProfiles, lang: u16) -> Option<String> {
    use windows::core::Interface;
    unsafe {
        let mgr: ITfInputProcessorProfileMgr = tsf.cast().ok()?;
        let e = mgr.EnumProfiles(lang).ok()?;
        loop {
            let mut p = [TF_INPUTPROCESSORPROFILE::default()];
            let mut got = 0u32;
            if e.Next(&mut p, &mut got).is_err() || got == 0 {
                return None;
            }
            let p = p[0];
            if p.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR && p.dwFlags & TF_IPP_FLAG_ENABLED != 0 {
                if let Ok(d) = tsf.GetLanguageProfileDescription(&p.clsid, lang, &p.guidProfile) {
                    let s = d.to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
    }
}

/// The registry name (KLID) of a layout handle: `00000409`, `00010409`, `E0010804`.
fn klid(id: isize) -> Option<String> {
    let hi = ((id as usize >> 16) & 0xFFFF) as u32;
    match hi & 0xF000 {
        // A layout variant (Dvorak, ...): its "Layout Id" names it.
        0xF000 => find_layout_id(hi & 0x0FFF),
        // An IME: the whole handle is its name.
        0xE000 => Some(format!("{:08X}", id as usize as u32)),
        _ => Some(format!("{hi:08X}")),
    }
}

fn reg_sz(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 260];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    ok.is_ok().then(|| wide_to_string(&buf)).filter(|s| !s.is_empty())
}

fn find_layout_id(want: u32) -> Option<String> {
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(LAYOUTS_KEY), 0, KEY_READ, &mut root).is_err() {
            return None;
        }
        let mut found = None;
        let mut i = 0;
        loop {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            i += 1;
            let k = wide_to_string(&name);
            let id = reg_sz(&format!("{LAYOUTS_KEY}\\{k}"), "Layout Id")
                .and_then(|s| u32::from_str_radix(s.trim(), 16).ok());
            if id == Some(want) {
                found = Some(k);
                break;
            }
        }
        let _ = RegCloseKey(root);
        found
    }
}

/// The layout's name in the Windows display language ("US", "Vietnamese").
fn layout_name(klid: &str) -> String {
    let key = format!("{LAYOUTS_KEY}\\{klid}");
    if let Some(src) = reg_sz(&key, "Layout Display Name") {
        let mut buf = [0u16; 128];
        let ok = unsafe { SHLoadIndirectString(&HSTRING::from(src), &mut buf, None) };
        if ok.is_ok() {
            let s = wide_to_string(&buf);
            if !s.is_empty() {
                return s;
            }
        }
    }
    reg_sz(&key, "Layout Text").unwrap_or_default()
}
