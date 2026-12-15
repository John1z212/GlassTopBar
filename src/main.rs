// Rustamic (Dynamic Rust)
// Copyright (C) 2026 AndrewNg (AndrewQng) <https://github.com/AndrewQng/DynamicRust>
// GlassTopBar is a modified version of it (December 2026); CHANGES.md lists what is different.
// SPDX-License-Identifier: GPL-3.0-only

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg_attr(target_os = "linux", path = "linux/audio.rs")]
#[cfg_attr(target_os = "macos", path = "macos/audio.rs")]
mod audio;
#[cfg(target_os = "windows")]
mod backdrop;
#[cfg(target_os = "windows")]
mod clipboard_win;
mod config;
#[cfg(target_os = "windows")]
mod cover;
mod i18n;
mod look;
mod lyrics;
#[cfg_attr(target_os = "linux", path = "linux/media.rs")]
#[cfg_attr(target_os = "macos", path = "macos/media.rs")]
mod media;
#[cfg_attr(target_os = "linux", path = "linux/notifications.rs")]
#[cfg_attr(target_os = "macos", path = "macos/notifications.rs")]
mod notifications;
#[cfg_attr(target_os = "linux", path = "linux/perf.rs")]
#[cfg_attr(target_os = "macos", path = "macos/perf.rs")]
mod perf;
#[cfg_attr(any(target_os = "linux", target_os = "macos"), path = "linux/renderer.rs")]
mod renderer;
#[cfg_attr(target_os = "linux", path = "linux/system.rs")]
#[cfg_attr(target_os = "macos", path = "macos/system.rs")]
mod system;
#[cfg_attr(target_os = "linux", path = "linux/tray.rs")]
#[cfg_attr(target_os = "macos", path = "macos/tray.rs")]
mod tray;
mod ui;

#[cfg(target_os = "windows")]
mod topbar;
mod reminders;
mod textedit;
mod widgets;
#[cfg(target_os = "windows")]
mod widgets_win;
#[cfg(target_os = "windows")]
mod kbd_win;
#[cfg(target_os = "windows")]
mod shell_win;
#[cfg(target_os = "windows")]
mod wpn_win;
#[cfg(target_os = "windows")]
mod notif_click;
#[cfg(target_os = "windows")]
mod win_app;

#[cfg(target_os = "linux")]
#[path = "linux/app.rs"]
mod linux_app;

#[cfg(target_os = "macos")]
#[path = "macos/app.rs"]
mod macos_app;

#[cfg(target_os = "windows")]
fn main() {
    // Helper process that turns the Windows toast banners back on if the app crashes.
    if let Some(pid) = wpn_win::watchdog_arg() {
        wpn_win::run_banner_watchdog(pid);
        return;
    }
    win_app::run();
}

#[cfg(target_os = "linux")]
fn main() {
    linux_app::run();
}

#[cfg(target_os = "macos")]
fn main() {
    macos_app::run();
}
