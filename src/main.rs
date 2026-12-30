// Rustamic (Dynamic Rust)
// Copyright (C) 2026 AndrewNg (AndrewQng) <https://github.com/AndrewQng/DynamicRust>
// GlassTopBar is a modified version of it (December 2026); CHANGES.md lists what is different.
// SPDX-License-Identifier: GPL-3.0-only

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod backdrop;
mod barshape;
mod clipboard_win;
mod config;
mod cover;
mod i18n;
mod kbd_win;
mod look;
mod lyrics;
mod media;
mod notif_click;
mod notifications;
mod perf;
mod reminders;
mod renderer;
mod shell_win;
mod popup_veil;
mod system;
mod textedit;
mod topbar;
mod tray;
mod ui;
mod update;
mod widgets;
mod widgets_win;
mod win_app;
mod wpn_win;

fn main() {
    // Helper process that turns the Windows toast banners back on if the app crashes.
    if let Some(pid) = wpn_win::watchdog_arg() {
        wpn_win::run_banner_watchdog(pid);
        return;
    }
    // Copy of this version that puts a newer one in its place.
    if let Some(pid) = update::swap_arg() {
        update::swap_version(pid);
        return;
    }
    win_app::run();
}
