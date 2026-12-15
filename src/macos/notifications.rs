use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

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

pub fn activate_notification_target(_target_hwnd: isize, app_match_hint: &str) {
    focus_macos_app(app_match_hint);
}

pub fn activate_media_target(
    raw_app_id: &str,
    app_name: &str,
    _title: &str,
    _artist: &str,
    _album: &str,
    _is_playing: bool,
    tab_hint: Option<BrowserTabHint>,
) {
    let raw_id = raw_app_id.to_string();
    let app = app_name.to_string();
    let _ = std::thread::Builder::new()
        .name("focus-macos".to_string())
        .stack_size(128 * 1024)
        .spawn(move || {
            if let Some(hint) = tab_hint {
                if !hint.tab_title.trim().is_empty() && activate_browser_tab(&raw_id, &hint.tab_title)
                {
                    return;
                }
            }
            if raw_id.contains('.')
                && Command::new("/usr/bin/open")
                    .args(["-b", &raw_id])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            {
                return;
            }
            focus_macos_app(&app);
        });
}

fn activate_browser_tab(bundle_id: &str, tab_title: &str) -> bool {
    let browser = match bundle_id {
        "com.google.Chrome" => "Google Chrome",
        "company.thebrowser.Browser" => "Arc",
        "com.brave.Browser" => "Brave Browser",
        "com.microsoft.edgemac" => "Microsoft Edge",
        _ => return false,
    };
    let escaped = tab_title.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        r#"tell application "{browser}"
            activate
            repeat with w in windows
                set idx to 1
                repeat with t in tabs of w
                    if (title of t) contains "{escaped}" then
                        set active tab index of w to idx
                        set index of w to 1
                        return "ok"
                    end if
                    set idx to idx + 1
                end repeat
            end repeat
        end tell"#
    );
    Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn focus_macos_app(hint: &str) {
    let q = hint.trim();
    if q.is_empty() {
        return;
    }
    let _ = Command::new("/usr/bin/open").args(["-a", q]).spawn();
}

pub fn start_notification_service(
    _wake_ui: Arc<dyn Fn() + Send + Sync>,
    initial_enabled: bool,
) -> NotificationController {
    let latest = Arc::new(Mutex::new(None));
    let enabled_flag = Arc::new(AtomicBool::new(initial_enabled));
    let (wake_tx, _wake_rx) = mpsc::channel::<NotifWake>();

    NotificationController {
        latest,
        enabled_flag,
        wake_tx,
    }
}
