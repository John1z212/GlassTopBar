use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use zbus::zvariant::OwnedValue;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotifBanner {
    pub id: u64,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub accent_hex: &'static str,
    pub badge_text: &'static str,
    pub target_hwnd: isize,
    pub app_match_hint: String,
    pub unread_count: u32,
    /// PNG/ICO bytes of the sending app's logo (toast notifications), when available.
    pub icon_png: Option<Arc<Vec<u8>>>,
}

pub struct NotificationController {
    pub latest: Arc<Mutex<Option<NotifBanner>>>,
    pub enabled_flag: Arc<AtomicBool>,
    pub wake_tx: Sender<NotifWake>,
}

#[derive(Clone, Copy, Debug)]
pub enum NotifWake {
    #[allow(dead_code)]
    ToastChanged,
    ConfigChanged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserTabHint {
    pub hwnd: isize,
    pub tab_index: Option<usize>,
    pub tab_title: String,
    pub video_id: Option<String>,
}

fn sanitize_notif_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars));
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in raw.chars() {
        let c = if ch.is_control() { ' ' } else { ch };
        if c == ' ' {
            if prev_space || out.is_empty() {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        out.push(c);
        count += 1;
        if count >= max_chars {
            break;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let nb = needle.as_bytes();
    let hb = haystack.as_bytes();
    if nb.is_empty() || nb.len() > hb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

fn classify_brand(
    app_name: &str,
    title: &str,
    body: &str,
) -> (&'static str, &'static str, Option<&'static str>) {
    let has = |needle: &str| {
        contains_ascii_ci(app_name, needle)
            || contains_ascii_ci(title, needle)
            || contains_ascii_ci(body, needle)
    };
    if has("threads") {
        return ("#E2E8F0", "@", Some("Threads"));
    }
    if has("instagram") {
        return ("#E1306C", "IG", Some("Instagram"));
    }
    if has("messenger") {
        return ("#A033FF", "M", Some("Messenger"));
    }
    if has("facebook") {
        return ("#1877F2", "f", Some("Facebook"));
    }
    if has("zalo") {
        return ("#0068FF", "Z", Some("Zalo"));
    }
    if has("discord") {
        return ("#5865F2", "D", Some("Discord"));
    }
    if has("telegram") {
        return ("#26A5E4", "TG", Some("Telegram"));
    }
    if has("slack") {
        return ("#E01E5A", "S", Some("Slack"));
    }
    if has("whatsapp") {
        return ("#25D366", "WA", Some("WhatsApp"));
    }
    if has("spotify") {
        return ("#1DB954", "SP", Some("Spotify"));
    }
    if has("thunderbird") || has("mail") || has("gmail") {
        return ("#38BDF8", "✉", None);
    }
    ("#38BDF8", "!", None)
}

fn notif_id(app: &str, title: &str, body: &str, seq: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.hash(&mut h);
    title.hash(&mut h);
    body.hash(&mut h);
    seq.hash(&mut h);
    h.finish().max(1)
}

pub fn activate_notification_target(_target_hwnd: isize, app_match_hint: &str) {
    focus_linux_app(app_match_hint);
}

pub fn activate_media_target(
    raw_app_id: &str,
    app_name: &str,
    _title: &str,
    _artist: &str,
    _album: &str,
    _is_playing: bool,
    _tab_hint: Option<BrowserTabHint>,
) {
    if raw_app_id.starts_with("org.mpris.MediaPlayer2.") {
        if let Ok(conn) = zbus::blocking::Connection::session() {
            let _ = conn.call_method(
                Some(raw_app_id),
                "/org/mpris/MediaPlayer2",
                Some("org.freedesktop.MediaPlayer2"),
                "Raise",
                &(),
            );
        }
    }
    focus_linux_app(app_name);
}

fn focus_linux_app(hint: &str) {
    let query = hint.trim();
    if query.is_empty() {
        return;
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let _ = Command::new("hyprctl")
            .args(["dispatch", "focuswindow", &format!("class:(?i){query}")])
            .status();
        return;
    }
    if Command::new("wmctrl")
        .args(["-x", "-a", query])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return;
    }
    let _ = Command::new("xdotool")
        .args(["search", "--name", query, "windowactivate"])
        .status();
}

pub fn start_notification_service(
    wake_ui: Arc<dyn Fn() + Send + Sync>,
    initial_enabled: bool,
) -> NotificationController {
    let latest = Arc::new(Mutex::new(None));
    let enabled_flag = Arc::new(AtomicBool::new(initial_enabled));
    let (wake_tx, wake_rx) = mpsc::channel::<NotifWake>();

    let latest_bg = latest.clone();
    let enabled_bg = enabled_flag.clone();

    let _ = std::thread::Builder::new()
        .name("notif-linux".to_string())
        .stack_size(256 * 1024)
        .spawn(move || {
            if let Ok(conn) = zbus::blocking::Connection::session() {
                let rules: [&str; 1] = [
                    "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
                ];
                let ok = conn
                    .call_method(
                        Some("org.freedesktop.DBus"),
                        "/org/freedesktop/DBus",
                        Some("org.freedesktop.DBus.Monitoring"),
                        "BecomeMonitor",
                        &(&rules[..], 0u32),
                    )
                    .is_ok();
                if ok {
                    let mut seq = 1u64;
                    let iter = zbus::blocking::MessageIterator::from(&conn);
                    for msg_res in iter {
                        let Ok(msg) = msg_res else {
                            break;
                        };
                        if !enabled_bg.load(Ordering::Relaxed) {
                            continue;
                        }
                        if msg.header().member().map(|m| m.as_str()) != Some("Notify") {
                            continue;
                        }
                        type NotifyArgs = (
                            String,
                            u32,
                            String,
                            String,
                            String,
                            Vec<String>,
                            HashMap<String, OwnedValue>,
                            i32,
                        );
                        let Ok((raw_app, _replaces, _icon, raw_summary, raw_body, _, _, _)) =
                            msg.body().deserialize::<NotifyArgs>()
                        else {
                            continue;
                        };
                        let app_clean = sanitize_notif_text(&raw_app, 48);
                        if contains_ascii_ci(&app_clean, "rustamic") {
                            continue;
                        }
                        let title = sanitize_notif_text(&raw_summary, 96);
                        let body = sanitize_notif_text(&raw_body, 160);
                        if title.is_empty() && body.is_empty() {
                            continue;
                        }
                        let (accent_hex, badge_text, brand_override) =
                            classify_brand(&app_clean, &title, &body);
                        let app_name = brand_override
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                if app_clean.is_empty() {
                                    "Notification".to_string()
                                } else {
                                    app_clean.clone()
                                }
                            });
                        let app_match_hint = if !app_clean.is_empty() {
                            app_clean
                        } else {
                            app_name.clone()
                        };
                        seq = seq.wrapping_add(1);
                        let banner = NotifBanner {
                            id: notif_id(&app_name, &title, &body, seq),
                            app_name,
                            title,
                            body,
                            accent_hex,
                            badge_text,
                            target_hwnd: 0,
                            app_match_hint,
                            unread_count: 0,
                            icon_png: None,
                        };
                        if let Ok(mut g) = latest_bg.lock() {
                            *g = Some(banner);
                        }
                        wake_ui();
                    }
                    return;
                }
            }
            drop(wake_rx);
        });

    NotificationController {
        latest,
        enabled_flag,
        wake_tx,
    }
}
