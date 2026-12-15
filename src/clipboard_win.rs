//! Plain text to and from the Windows clipboard (the code of a look). Used only on a click.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

/// Another app may be using the clipboard for a moment: a few short tries.
fn open(hwnd: HWND) -> bool {
    for _ in 0..4 {
        if unsafe { OpenClipboard(hwnd) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    false
}

unsafe fn put(wide: &[u16]) -> windows::core::Result<()> {
    EmptyClipboard()?;
    let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2)?;
    let p = GlobalLock(mem) as *mut u16;
    if p.is_null() {
        let _ = GlobalFree(mem);
        return Err(windows::core::Error::from_win32());
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
    let _ = GlobalUnlock(mem);
    // The clipboard owns the memory from here on, unless this fails.
    if let Err(e) = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(mem.0)) {
        let _ = GlobalFree(mem);
        return Err(e);
    }
    Ok(())
}

pub fn set_text(hwnd: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    if !open(hwnd) {
        return false;
    }
    unsafe {
        let ok = put(&wide).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

/// The text in the clipboard, at most its first 4000 units.
pub fn get_text(hwnd: HWND) -> Option<String> {
    if !open(hwnd) {
        return None;
    }
    unsafe {
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(p, (GlobalSize(mem) / 2).min(4000));
            let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let s = String::from_utf16_lossy(&units[..len]);
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replaces the clipboard's text, so it runs only when asked for (`--ignored`).
    #[test]
    #[ignore]
    fn text_survives_the_clipboard() {
        let code = crate::look::Look::default().to_code();
        assert!(set_text(HWND::default(), &code));
        assert_eq!(get_text(HWND::default()), Some(code));
    }
}
