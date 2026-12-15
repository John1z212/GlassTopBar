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
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::config::AppConfig;

/// Bar height in DIPs (same as the YASB bar it replaces: `dimensions.height: 40`).
pub const BAR_H: f32 = 40.0;
/// Gap between the bar bubble and the left/right screen edges.
pub const MARGIN_X: f32 = 2.0;
/// Gap between the bar bubble and the top screen edge.
pub const MARGIN_TOP: f32 = 2.0;
/// Gap between the bar bubble and the windows below it (part of the reserved AppBar strip).
pub const MARGIN_BOTTOM: f32 = 2.0;
/// Y of the collapsed pill inside the Island canvas (`UiState::capsule_y` base for "pill" shape).
const ISLAND_PILL_Y_IN_CANVAS: f32 = 12.0;
/// Collapsed pill height for top docks (`UiState::compact_pill_h`).
const ISLAND_PILL_H: f32 = 38.0;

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
}

#[derive(Clone, Copy)]
struct Reservation {
    hwnd: HWND,
    mon: RECT,
    reserve_h: i32,
    granted_top: i32,
}

thread_local! {
    static LAYOUT: Cell<Option<Layout>> = const { Cell::new(None) };
    static RESERVATION: Cell<Option<Reservation>> = const { Cell::new(None) };
}

/// Top Bar is built in: always on while the Island is docked top-center.
pub fn is_active(cfg: &AppConfig) -> bool {
    !matches!(
        cfg.dock_position.as_str(),
        "taskbar-left" | "top-left" | "top-right" | "custom"
    )
}

/// Island canvas Y offset (DIPs, relative to the bar strip top) that vertically centers the
/// collapsed pill inside the bar bubble, or `None` when the Top Bar is off.
pub fn island_canvas_offset_dip(cfg: &AppConfig) -> Option<f32> {
    if !is_active(cfg) {
        return None;
    }
    let pill_h = ISLAND_PILL_H * cfg.scale.clamp(0.85, 1.25);
    let pill_top = MARGIN_TOP + (BAR_H - pill_h) * 0.5;
    Some(pill_top - ISLAND_PILL_Y_IN_CANVAS)
}

pub fn layout() -> Option<Layout> {
    LAYOUT.with(|l| l.get())
}

pub fn set_layout(l: Option<Layout>) {
    LAYOUT.with(|c| c.set(l));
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

/// Reserves the top strip of `mon` (bar + margins) for `hwnd` as a top AppBar.
/// Returns the top Y (physical px) Windows granted to us (below any other top AppBar).
pub fn reserve(hwnd: HWND, mon: RECT, scale: f32) -> i32 {
    let reserve_h = ((MARGIN_TOP + BAR_H + MARGIN_BOTTOM) * scale).round() as i32;
    let prev = RESERVATION.with(|r| r.get());
    if prev.is_some_and(|p| p.hwnd != hwnd) {
        release();
    }
    let registered = RESERVATION.with(|r| r.get()).is_some();
    if !registered {
        let mut abd = appbar_data(hwnd);
        unsafe {
            SHAppBarMessage(ABM_NEW, &mut abd);
        }
    }
    let mut abd = appbar_data(hwnd);
    abd.rc = RECT {
        left: mon.left,
        top: mon.top,
        right: mon.right,
        bottom: mon.top + reserve_h,
    };
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        abd.rc.bottom = abd.rc.top + reserve_h;
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
    let granted_top = abd.rc.top;
    RESERVATION.with(|r| {
        r.set(Some(Reservation {
            hwnd,
            mon,
            reserve_h,
            granted_top,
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
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
    }
    abd.rc.top != res.granted_top
}

/// Gives the reserved strip back to Windows (no-op when nothing is reserved).
pub fn release() {
    if let Some(res) = RESERVATION.with(|r| r.take()) {
        let mut abd = appbar_data(res.hwnd);
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
    }
    set_layout(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_only_for_top_center() {
        let mut cfg = AppConfig::default();
        assert!(is_active(&cfg));
        for dock in ["taskbar-left", "top-left", "top-right", "custom"] {
            cfg.dock_position = dock.to_string();
            assert!(!is_active(&cfg));
            assert!(island_canvas_offset_dip(&cfg).is_none());
        }
    }

    #[test]
    fn island_pill_is_centered_in_bar() {
        let cfg = AppConfig::default();
        let off = island_canvas_offset_dip(&cfg).unwrap();
        let pill_top = off + ISLAND_PILL_Y_IN_CANVAS;
        let pill_bottom = pill_top + ISLAND_PILL_H;
        let gap_top = pill_top - MARGIN_TOP;
        let gap_bottom = (MARGIN_TOP + BAR_H) - pill_bottom;
        assert!((gap_top - gap_bottom).abs() < 0.01);
    }
}
