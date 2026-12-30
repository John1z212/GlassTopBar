// GlassTopBar: what a click on a notification does, the same as clicking it in Windows.
//
// - Zalo: its own popup (out of sight while the island shows the message) is clicked, which opens
//   that conversation.
// - A toast that carries a link (a Snipping Tool capture): the link is opened.
// - A toast whose app registered an activator: the app gets the toast's launch arguments.
//   Electron apps (Discord) leave those out of the toast and go by its tag.
// - Nothing of that worked: the app's window is brought to the front.

use windows::core::{w, Interface, GUID, HSTRING, PCWSTR, VARIANT};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{
    CoAllowSetForegroundWindow, CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER,
    CLSCTX_LOCAL_SERVER,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_TextControlTypeId,
};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, IsWindow, IsWindowVisible, SW_SHOWNORMAL,
};

use crate::notifications::{bring_window_to_front, window_exe_name, NotifBanner};

/// `System.AppUserModel.ToastActivatorCLSID`
const TOAST_ACTIVATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 26,
};
/// `System.AppUserModel.ID`
const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: TOAST_ACTIVATOR.fmtid,
    pid: 5,
};

/// True if the app was told about the click. Runs on a thread with COM up.
pub fn open(n: &NotifBanner) -> bool {
    if n.popup_hwnd != 0 {
        return click_popup(HWND(n.popup_hwnd as *mut _), &n.title);
    }
    if n.toast_id == 0 {
        return false;
    }
    let Some(toast) = crate::wpn_win::toast(n.toast_id) else { return false };
    if open_toast(&toast).is_none() {
        return false;
    }
    // Windows takes a clicked toast out of the notification center.
    if let Ok(l) = windows::UI::Notifications::Management::UserNotificationListener::Current() {
        let _ = l.RemoveNotification(n.toast_id);
    }
    true
}

/// Starts the app a toast came from (an app already running shows its window).
pub fn start_sender(toast_id: u32) {
    if let Some(t) = (toast_id != 0).then(|| crate::wpn_win::toast(toast_id)).flatten() {
        start_app(&t.app);
    }
}

fn start_app(app: &str) {
    let target = HSTRING::from(format!("shell:AppsFolder\\{app}"));
    unsafe {
        let _ = ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// The toast's link, or its arguments handed to the app's activator.
fn open_toast(t: &crate::wpn_win::Toast) -> Option<()> {
    let doc = XmlDocument::new().ok()?;
    doc.LoadXml(&HSTRING::from(t.xml.as_str())).ok()?;
    let toast = doc.DocumentElement().ok()?;
    let launch = toast.GetAttribute(&HSTRING::from("launch")).ok()?;
    let kind = toast.GetAttribute(&HSTRING::from("activationType")).ok()?.to_string();
    if kind.eq_ignore_ascii_case("protocol") {
        let uri = windows::Foundation::Uri::CreateUri(&launch).ok()?;
        let done = windows::System::Launcher::LaunchUriAsync(&uri).ok()?.get().ok()?;
        return done.then_some(());
    }
    let clsid = activator(&t.app)?;
    let electron = if launch.is_empty() && !t.tag.is_empty() { electron_exe(&clsid) } else { None };
    let args = if electron.is_some() {
        HSTRING::from(format!("type=click&tag={}", t.tag))
    } else {
        launch
    };
    unsafe {
        let cb: INotificationActivationCallback = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER).ok()?;
        let _ = CoAllowSetForegroundWindow(&cb, None);
        cb.Activate(&HSTRING::from(t.app.as_str()), &args, &[]).ok()?;
    }
    if let Some(exe) = electron {
        // Started again since the message, the app doesn't know it any more: its window, then.
        std::thread::sleep(std::time::Duration::from_millis(400));
        match app_window(&exe) {
            Some(h) => unsafe { bring_window_to_front(h) },
            None => start_app(&t.app),
        }
    }
    Some(())
}

/// The COM class an app registered for clicks on its toasts: in the registry, or on its Start
/// menu shortcut.
fn activator(app: &str) -> Option<GUID> {
    if let Some(id) = reg_text(&format!("AppUserModelId\\{app}"), w!("CustomActivator")) {
        return unsafe { windows::Win32::System::Com::CLSIDFromString(&HSTRING::from(id)).ok() };
    }
    let mut dirs: Vec<std::path::PathBuf> = ["APPDATA", "ProgramData"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|d| std::path::Path::new(&d).join("Microsoft\\Windows\\Start Menu\\Programs"))
        .collect();
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
                if let Some(id) = shortcut_activator(&path, app) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn shortcut_activator(lnk: &std::path::Path, app: &str) -> Option<GUID> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(lnk), None).ok()?;
        let id = item.GetString(&APP_ID).ok()?;
        let same = id.to_string().is_ok_and(|s| s.eq_ignore_ascii_case(app));
        CoTaskMemFree(Some(id.0 as *const _));
        if !same {
            return None;
        }
        item.GetCLSID(&TOAST_ACTIVATOR).ok()
    }
}

/// The file name of the Electron app an activator belongs to, if it is one.
fn electron_exe(clsid: &GUID) -> Option<String> {
    let cmd = reg_text(&format!("CLSID\\{{{clsid:?}}}\\LocalServer32"), PCWSTR::null())?;
    let cmd = cmd.trim_start_matches('"').to_ascii_lowercase();
    let exe = std::path::Path::new(&cmd[..cmd.find(".exe")? + 4]);
    let res = exe.parent()?.join("resources");
    if !res.join("app.asar").exists() && !res.join("app").exists() {
        return None;
    }
    Some(exe.file_name()?.to_string_lossy().into_owned())
}

/// A visible window with a title that belongs to `exe`.
fn app_window(exe: &str) -> Option<HWND> {
    struct Find<'a> {
        exe: &'a str,
        hwnd: Option<HWND>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        if IsWindowVisible(h).as_bool()
            && GetWindowTextLengthW(h) > 0
            && window_exe_name(h).is_some_and(|e| e == f.exe)
        {
            f.hwnd = Some(h);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut f = Find { exe, hwnd: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Find as isize));
    }
    f.hwnd
}

/// A text value under `Software\Classes` (the user's, else the machine's).
fn reg_text(key: &str, value: PCWSTR) -> Option<String> {
    let key = HSTRING::from(format!("Software\\Classes\\{key}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| {
        let mut buf = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let r = unsafe {
            RegGetValueW(root, &key, value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        let n = (size as usize / 2).saturating_sub(1).min(buf.len());
        (r.is_ok() && n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
    })
}

// ---------------------------------------------------------------- UI Automation

fn uia() -> Option<IUIAutomation> {
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() }
}

/// Presses the element, or the nearest one around it that can be pressed.
fn press(uia: &IUIAutomation, el: IUIAutomationElement) -> bool {
    unsafe {
        let Ok(walker) = uia.RawViewWalker() else { return false };
        let mut el = el;
        for _ in 0..8 {
            let invoke = el
                .GetCurrentPattern(UIA_InvokePatternId)
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>());
            if let Ok(p) = invoke {
                return p.Invoke().is_ok();
            }
            let Ok(up) = walker.GetParentElement(&el) else { return false };
            el = up;
        }
    }
    false
}

/// Clicks a message popup where the sender's name is (which opens the conversation).
fn click_popup(hwnd: HWND, title: &str) -> bool {
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return false;
        }
        let Some(uia) = uia() else { return false };
        let Ok(root) = uia.ElementFromHandle(hwnd) else { return false };
        let Ok(cond) = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_TextControlTypeId.0),
        ) else {
            return false;
        };
        let Ok(all) = root.FindAll(TreeScope_Descendants, &cond) else { return false };
        for i in 0..all.Length().unwrap_or(0) {
            let Ok(el) = all.GetElement(i) else { continue };
            let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
            let name: String = name.trim().chars().take(160).collect();
            // Another message since: the popup is that one's now.
            if name == title {
                return press(&uia, el);
            }
        }
    }
    false
}
