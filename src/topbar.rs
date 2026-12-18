// Rustamic (Dynamic Rust) — Top Bar mode
// SPDX-License-Identifier: GPL-3.0-only
//
// Modification (2026-12-08): the Island itself can stretch into a full-width liquid-glass bar.
// The Island window grows to the monitor width; its whole existing UI is translated (not changed)
// to the middle, and the bar bubble is drawn by the same renderer and the same real-time DWM
// backdrop blur as the Island capsule. The window registers as a Windows AppBar (like YASB's
// `windows_app_bar`) so maximized/snapped windows stay below the bar.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::shell_win::with_explorer_first;
use crate::ui::CAPSULE_Y;

/// Bar height in DIPs (same as the YASB bar it replaces: `dimensions.height: 40`).
pub const BAR_H: f32 = 40.0;
/// Gap between the bar bubble and the left/right screen edges.
pub const MARGIN_X: f32 = 2.0;
/// Gap between the bar bubble and the top screen edge.
pub const MARGIN_TOP: f32 = 2.0;
/// Gap between the bar bubble and the windows below it (part of the reserved AppBar strip).
pub const MARGIN_BOTTOM: f32 = 2.0;
/// Collapsed pill height (`UiState::compact_pill_h`).
const ISLAND_PILL_H: f32 = 38.0;

/// Island canvas Y offset (DIPs, relative to the bar strip top) that vertically centers the
/// collapsed pill inside the bar bubble, with the bar at size `k`.
pub fn island_offset_y(k: f32) -> f32 {
    (MARGIN_TOP + (BAR_H - ISLAND_PILL_H) * 0.5) * k - CAPSULE_Y
}

/// AppBar notifications from the shell (sent to the Island window).
pub const WM_APP_TOPBAR_CB: u32 = WM_APP + 40;
/// Deferred re-layout after another AppBar moved.
pub const WM_APP_TOPBAR_RESEAT: u32 = WM_APP + 41;

/// Geometry of the stretched Island, in canvas DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Horizontal shift applied to the whole (unchanged) Island UI to keep it centered.
    pub offset_x: f32,
    pub bar_x: f32,
    pub bar_y: f32,
    pub bar_w: f32,
    pub bar_h: f32,
    /// Size of the whole bar (its margins included).
    pub k: f32,
}

#[derive(Clone, Copy)]
struct Reservation {
    hwnd: HWND,
    mon: RECT,
    reserve_h: i32,
    granted_top: i32,
    k: f32,
}

thread_local! {
    static LAYOUT: Cell<Option<Layout>> = const { Cell::new(None) };
    static RESERVATION: Cell<Option<Reservation>> = const { Cell::new(None) };
}

pub fn layout() -> Option<Layout> {
    LAYOUT.with(|l| l.get())
}

pub fn set_layout(l: Layout) {
    LAYOUT.with(|c| c.set(Some(l)));
}

/// Horizontal shift of the Island UI inside its (possibly stretched) window, in DIPs.
pub fn island_dx() -> f32 {
    layout().map(|l| l.offset_x).unwrap_or(0.0)
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APP_TOPBAR_CB,
        uEdge: ABE_TOP,
        ..Default::default()
    }
}

/// The top Y (physical px) Windows granted to the bar on `mon`, when it is reserved there.
pub fn granted_top(hwnd: HWND, mon: RECT) -> Option<i32> {
    RESERVATION.with(|r| r.get()).filter(|r| r.hwnd == hwnd && r.mon == mon).map(|r| r.granted_top)
}

/// The bar size the reserved strip is for.
pub fn reserved_k() -> Option<f32> {
    RESERVATION.with(|r| r.get()).map(|r| r.k)
}

/// Reserves the top strip of `mon` (bar of size `k` + margins) for `hwnd` as a top AppBar.
/// Returns the top Y (physical px) Windows granted to us (below any other top AppBar).
pub fn reserve(hwnd: HWND, mon: RECT, scale: f32, k: f32) -> i32 {
    let reserve_h = ((MARGIN_TOP + BAR_H + MARGIN_BOTTOM) * k * scale).round() as i32;
    let prev = RESERVATION.with(|r| r.get());
    if prev.is_some_and(|p| p.hwnd != hwnd) {
        release();
    }
    let registered = RESERVATION.with(|r| r.get()).is_some();
    let mut abd = appbar_data(hwnd);
    abd.rc = RECT {
        left: mon.left,
        top: mon.top,
        right: mon.right,
        bottom: mon.top + reserve_h,
    };
    with_explorer_first(|| unsafe {
        if !registered {
            SHAppBarMessage(ABM_NEW, &mut appbar_data(hwnd));
        }
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        abd.rc.bottom = abd.rc.top + reserve_h;
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    });
    let granted_top = abd.rc.top;
    RESERVATION.with(|r| {
        r.set(Some(Reservation {
            hwnd,
            mon,
            reserve_h,
            granted_top,
            k,
        }))
    });
    granted_top
}

/// Re-applies the reservation after another AppBar changed. Returns `true` when our granted
/// position moved (the caller should re-position the Island window).
pub fn reseat() -> bool {
    let Some(res) = RESERVATION.with(|r| r.get()) else {
        return false;
    };
    let mut abd = appbar_data(res.hwnd);
    abd.rc = RECT {
        left: res.mon.left,
        top: res.mon.top,
        right: res.mon.right,
        bottom: res.mon.top + res.reserve_h,
    };
    with_explorer_first(|| unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut abd) });
    abd.rc.top != res.granted_top
}

/// Gives the reserved strip back to Windows (no-op when nothing is reserved).
pub fn release() {
    if let Some(res) = RESERVATION.with(|r| r.take()) {
        let mut abd = appbar_data(res.hwnd);
        with_explorer_first(|| unsafe { SHAppBarMessage(ABM_REMOVE, &mut abd) });
    }
    LAYOUT.with(|c| c.set(None));
}

/// Whether Windows keeps the reserved strip out of the monitor's work area.
pub fn is_kept() -> bool {
    let Some(res) = RESERVATION.with(|r| r.get()) else {
        return true;
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mon = MonitorFromRect(&res.mon, MONITOR_DEFAULTTONEAREST);
        !GetMonitorInfoW(mon, &mut info).as_bool()
            || info.rcWork.top >= res.granted_top + res.reserve_h
    }
}

/// Forgets the reservation without giving it back: after Explorer restarted (it knows no AppBar
/// then), `reserve` registers the bar again. Harmless when Explorer still has it.
pub fn forget() {
    RESERVATION.with(|r| r.set(None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_pill_is_centered_in_bar() {
        for k in [0.8, 1.0, 1.1] {
            let pill_top = island_offset_y(k) + CAPSULE_Y;
            let pill_bottom = pill_top + ISLAND_PILL_H * k;
            let gap_top = pill_top - MARGIN_TOP * k;
            let gap_bottom = (MARGIN_TOP + BAR_H) * k - pill_bottom;
            assert!((gap_top - gap_bottom).abs() < 0.01);
        }
    }
}
