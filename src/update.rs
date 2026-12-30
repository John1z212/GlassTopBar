//! A newer version: finding it on GitHub, fetching it and putting it in this one's place.
//!
//! One thread asks GitHub shortly after the start and then once a day. Nothing is fetched until
//! the user clicks. What is fetched is taken only if it is the file GitHub published (SHA-256).
//! A copy of this version then waits for the app to end, swaps the files and starts the new one;
//! if that one does not come up, this version comes back.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    PROCESS_CREATION_FLAGS, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_COMMAND};

use crate::lyrics::WinHttpClient;

pub const MINE: &str = env!("CARGO_PKG_VERSION");
/// The page of the newest version.
pub const PAGE: &str = "https://github.com/John1z212/GlassTopBar/releases/latest";
const ASK: &str = "/repos/John1z212/GlassTopBar/releases/latest";
/// No version is larger. One that says so is not taken.
const LARGEST: u64 = 64 << 20;

/// First look after the start (by then the copy that put this version here has ended), and again
/// later: once a day, sooner after a look that got no answer.
const FIRST: Duration = Duration::from_secs(30);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const AGAIN: Duration = Duration::from_secs(30 * 60);

/// Arguments: of the copy that swaps the files (then the app's process id), and of this version
/// when it comes back after the new one failed.
const SWAP_ARG: &str = "--swap-version";
const FAILED_ARG: &str = "--update-failed";

/// The app has to end within `ENDS`; the new one has to show its window within `COMES` and to last
/// for `LASTS` from then on.
const ENDS: Duration = Duration::from_secs(60);
const COMES: Duration = Duration::from_secs(40);
const LASTS: Duration = Duration::from_secs(15);
const LOOK: Duration = Duration::from_millis(200);
/// An antivirus may hold a new file for a moment.
const TRIES: u32 = 12;
const PAUSE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The user has not asked for it yet.
    Waits,
    /// Being fetched (percent).
    Comes(u8),
    /// Fetched; the app closes and comes back.
    Opens,
    Failed,
}

/// A newer version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// Bytes to fetch (0 = not known).
    pub size: usize,
    pub step: Step,
}

/// How the last look for a newer version went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    None,
    Asking,
    Newest,
    NoAnswer,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub offer: Option<Offer>,
    pub look: Look,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// Look by itself, or not.
    Auto(bool),
    Check,
    Fetch,
}

// ---------------------------------------------------------------- what GitHub says

#[derive(Clone, Debug, PartialEq, Eq)]
struct Release {
    version: String,
    /// `None` if it can't be told what the file must be: then only the user can fetch it.
    file: Option<Published>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Published {
    size: usize,
    sha: [u8; 32],
}

fn file_name(version: &str) -> String {
    format!("GlassTopBar-v{version}-windows-x64.exe")
}

/// The numbers of a version such as "v1.3.7".
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|part| part.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

/// The version in GitHub's `answer`: `Err` if it is none, `Ok(None)` if not newer than `mine`. It
/// is written anew from its numbers, so nothing else from the net is ever shown or asked for.
fn newer(answer: &str, mine: &str) -> Result<Option<Release>, ()> {
    let answer: Value = serde_json::from_str(answer).map_err(drop)?;
    let theirs = answer.get("tag_name").and_then(Value::as_str).and_then(numbers).ok_or(())?;
    if theirs <= numbers(mine).ok_or(())? {
        return Ok(None);
    }
    let version = theirs.map(|part| part.to_string()).join(".");
    let file = published(&answer, &file_name(&version));
    Ok(Some(Release { version, file }))
}

fn published(answer: &Value, name: &str) -> Option<Published> {
    let all = answer.get("assets")?.as_array()?;
    let file = all.iter().find(|file| file.get("name").and_then(Value::as_str) == Some(name))?;
    let size = file.get("size")?.as_u64().filter(|size| (1..=LARGEST).contains(size))?;
    let digest = file.get("digest")?.as_str()?.strip_prefix("sha256:")?;
    if digest.len() != 64 || !digest.is_ascii() {
        return None;
    }
    let mut sha = [0; 32];
    for (i, byte) in sha.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(Published { size: size as usize, sha })
}

// ---------------------------------------------------------------- files

/// The newer version until it takes its place, the copy of this one, and what had to make room.
fn beside(exe: &Path, end: &str) -> PathBuf {
    exe.with_extension(end)
}

/// SHA-256.
fn hash(bytes: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut out) }.is_ok().then_some(out)
}

/// Lays the newer version down at `new`, if it is the file that was published.
fn keep(new: &Path, bytes: &[u8], sha: &[u8; 32]) -> io::Result<()> {
    let is_it = |bytes: &[u8]| match hash(bytes) {
        Some(found) if found == *sha => Ok(()),
        _ => Err(io::Error::other("not the file that was published")),
    };
    is_it(bytes)?;
    let write = || {
        let mut file = File::create(new)?;
        file.write_all(bytes)?;
        // Not only in memory: the power may fail right after the swap.
        file.sync_all()?;
        drop(file);
        is_it(&fs::read(new)?)
    };
    write().inspect_err(|_| drop(fs::remove_file(new)))
}

/// A copy of this version beside itself: a program that runs can't be written over.
fn step_aside(exe: &Path) -> io::Result<PathBuf> {
    let old = beside(exe, "old");
    fs::copy(exe, &old)?;
    File::options().write(true).open(&old)?.sync_all()?;
    Ok(old)
}

/// Whether files can be put where the app is. It is not so in `Program Files`.
fn can_write(exe: &Path) -> bool {
    let probe = beside(exe, "new");
    fs::write(&probe, "").and_then(|()| fs::remove_file(&probe)).is_ok()
}

/// Removes what an update has left.
fn tidy() {
    if let Ok(exe) = std::env::current_exe() {
        for end in ["new", "old", "gone"] {
            let _ = fs::remove_file(beside(&exe, end));
        }
    }
}

fn patiently(does: impl Fn() -> io::Result<()>) -> io::Result<()> {
    for _ in 1..TRIES {
        match does() {
            // Waiting brings no file that is not there.
            Err(e) if e.kind() != io::ErrorKind::NotFound => sleep(PAUSE),
            done => return done,
        }
    }
    does()
}

/// Puts the file `from` at `exe`. If that fails all is as it was.
fn take_place(from: &Path, exe: &Path) -> io::Result<()> {
    // One step, so there always is an app at `exe`; two only while something still runs from there.
    if patiently(|| fs::rename(from, exe)).is_ok() {
        return Ok(());
    }
    fs::metadata(from)?;
    let gone = beside(exe, "gone");
    let _ = fs::remove_file(&gone);
    fs::rename(exe, &gone)?;
    patiently(|| fs::rename(from, exe)).inspect_err(|_| drop(patiently(|| fs::rename(&gone, exe))))
}

// ---------------------------------------------------------------- the swap

/// `--swap-version <pid>`: this is the copy that puts the newer version in the app's place.
pub fn swap_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != SWAP_ARG {
        return None;
    }
    args.next()?.parse().ok()
}

/// Waits for the app to end, swaps the files and starts the new version. If that one does not come
/// up, the version before is put back and started.
pub fn swap_version(pid: u32) {
    // This copy lies beside the app, under its name but for the end.
    let Ok(old) = std::env::current_exe() else { return };
    let exe = beside(&old, "exe");
    if !ended(pid) {
        return;
    }
    if take_place(&beside(&exe, "new"), &exe).is_ok() {
        if Command::new(&exe).spawn().is_ok_and(|app| comes_up(app, bar_of)) {
            return;
        }
        let _ = take_place(&old, &exe);
    }
    let _ = Command::new(&exe).arg(FAILED_ARG).spawn();
}

/// Starts the copy that waits for this app to end.
fn hand_over(old: &Path) -> io::Result<()> {
    let start = |flags: PROCESS_CREATION_FLAGS| {
        let flags = (CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | flags).0;
        Command::new(old).args([SWAP_ARG, &std::process::id().to_string()]).creation_flags(flags).spawn()
    };
    // It has to outlive the app; some jobs do not allow leaving them.
    start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(Default::default())).map(drop)
}

fn ended(pid: u32) -> bool {
    unsafe {
        // One that is gone already can't be opened any more.
        let Ok(app) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let gone = WaitForSingleObject(app, ENDS.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(app);
        gone
    }
}

/// Which process has the bar's window.
fn bar_of() -> Option<u32> {
    let mut owner = 0;
    unsafe {
        let window = FindWindowW(crate::win_app::CLASS_NAME, PCWSTR::null()).ok()?;
        (GetWindowThreadProcessId(window, Some(&mut owner)) != 0).then_some(owner)
    }
}

/// `bar_of` tells which process has the bar's window.
fn comes_up(mut app: Child, bar_of: impl Fn() -> Option<u32>) -> bool {
    let began = Instant::now();
    let mut shown = None;
    loop {
        // Closed by the user: that is no fault.
        if let Ok(Some(status)) = app.try_wait() {
            return status.success();
        }
        if shown.is_none() && bar_of() == Some(app.id()) {
            shown = Some(Instant::now());
        }
        match shown {
            Some(at) if at.elapsed() >= LASTS => return true,
            None if began.elapsed() >= COMES => {
                let _ = app.kill();
                let _ = app.wait();
                return false;
            }
            _ => sleep(LOOK),
        }
    }
}

// ---------------------------------------------------------------- the thread

pub struct Updater {
    tx: Sender<Cmd>,
    news: Arc<Mutex<News>>,
}

impl Updater {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn news(&self) -> News {
        self.news.lock().map(|n| n.clone()).unwrap_or_default()
    }
}

/// `msg` is posted to `hwnd` whenever there is news.
pub fn start(hwnd: isize, msg: u32, auto: bool) -> Updater {
    let (tx, rx) = std::sync::mpsc::channel();
    let news = Arc::new(Mutex::new(News::default()));
    let worker = Worker { hwnd, msg, news: news.clone(), came_back: std::env::args().any(|a| a == FAILED_ARG) };
    let _ = std::thread::Builder::new()
        .name("update".to_string())
        .stack_size(512 * 1024)
        .spawn(move || worker.run(rx, auto));
    Updater { tx, news }
}

struct Worker {
    hwnd: isize,
    msg: u32,
    news: Arc<Mutex<News>>,
    /// The newer version did not run: this one was put back.
    came_back: bool,
}

/// How an update went, if it did not fail.
enum Done {
    /// The app has to close now.
    HandedOver,
    /// Only the user can do it: the page is open.
    ByHand,
    /// There is none any more.
    Nothing,
}

impl Worker {
    fn run(mut self, rx: Receiver<Cmd>, mut auto: bool) {
        // Opening the page goes through the shell, which wants it.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut due = Instant::now() + FIRST;
        let mut first = true;
        loop {
            let got = if auto || first {
                // In parts: a wait does not count the time the computer sleeps.
                rx.recv_timeout(due.saturating_duration_since(Instant::now()).min(AGAIN))
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match got {
                Ok(Cmd::Auto(on)) => auto = on,
                Ok(Cmd::Check) => {
                    self.tell(|n| n.look = Look::Asking);
                    let found = self.look();
                    self.tell(|n| n.look = if found { Look::Newest } else { Look::NoAnswer });
                }
                Ok(Cmd::Fetch) => {
                    if self.fetch() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() >= due => {
                    if std::mem::take(&mut first) {
                        tidy();
                    }
                    if auto || self.came_back {
                        due = Instant::now() + if self.look() { DAY } else { AGAIN };
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn tell(&self, change: impl FnOnce(&mut News)) {
        if let Ok(mut news) = self.news.lock() {
            change(&mut news);
        }
        unsafe {
            let _ = PostMessageW(HWND(self.hwnd as *mut _), self.msg, WPARAM(0), LPARAM(0));
        }
    }

    /// Looks for a newer version. Whether there was an answer.
    fn look(&mut self) -> bool {
        let Ok(found) = ask(&mut WinHttpClient::new()) else { return false };
        let step = if std::mem::take(&mut self.came_back) { Step::Failed } else { Step::Waits };
        self.tell(|n| n.offer = found.map(|new| offer(&new, step)));
        true
    }

    /// Whether the app is closing for the newer version.
    fn fetch(&self) -> bool {
        let step = |step: Step| {
            self.tell(|n| {
                if let Some(o) = &mut n.offer {
                    o.step = step;
                }
            })
        };
        step(Step::Comes(0));
        match self.bring() {
            Ok(Done::HandedOver) => {
                step(Step::Opens);
                unsafe {
                    let quit = WPARAM(crate::tray::CMD_QUIT as usize);
                    let _ = PostMessageW(HWND(self.hwnd as *mut _), WM_COMMAND, quit, LPARAM(0));
                }
                return true;
            }
            Ok(Done::ByHand) => step(Step::Waits),
            Ok(Done::Nothing) => self.tell(|n| n.offer = None),
            Err(()) => step(Step::Failed),
        }
        false
    }

    fn bring(&self) -> Result<Done, ()> {
        let mut client = WinHttpClient::new();
        // Asked again: the one found may be days old.
        let Some(new) = ask(&mut client)? else { return Ok(Done::Nothing) };
        let exe = std::env::current_exe().map_err(drop)?;
        let Some(file) = new.file.filter(|_| can_write(&exe)) else {
            crate::widgets_win::open_settings(PAGE);
            return Ok(Done::ByHand);
        };
        self.tell(|n| n.offer = Some(offer(&new, Step::Comes(0))));
        let path = format!("/John1z212/GlassTopBar/releases/download/v{}/{}", new.version, file_name(&new.version));
        let mut told = 0;
        let bytes = client.download("github.com", &path, file.size, &mut |got| {
            let percent = (got * 100 / file.size).min(100) as u8;
            if percent != told {
                told = percent;
                self.tell(|n| n.offer = Some(offer(&new, Step::Comes(percent))));
            }
        });
        keep(&beside(&exe, "new"), &bytes.ok_or(())?, &file.sha).map_err(drop)?;
        step_aside(&exe).and_then(|old| hand_over(&old)).map_err(drop)?;
        Ok(Done::HandedOver)
    }
}

fn offer(new: &Release, step: Step) -> Offer {
    Offer { version: new.version.clone(), size: new.file.map_or(0, |f| f.size), step }
}

fn ask(client: &mut WinHttpClient) -> Result<Option<Release>, ()> {
    let (status, answer) = client.get("api.github.com", ASK, "Accept: application/vnd.github+json\r\n")?;
    if status != 200 {
        return Err(());
    }
    newer(&answer, MINE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    fn told(tag: &str) -> Option<String> {
        newer(&format!(r#"{{"tag_name": "{tag}", "name": "x"}}"#), "1.0.9").ok()?.map(|new| new.version)
    }

    #[test]
    fn only_a_newer_version_is_told() {
        assert_eq!(told("v1.0.10").as_deref(), Some("1.0.10"), "by its numbers, not its letters");
        assert_eq!((told("1.1.0").as_deref(), told("v2.0.0").as_deref()), (Some("1.1.0"), Some("2.0.0")));
        for tag in ["v1.0.9", "v1.0.8", "v0.9.99"] {
            assert_eq!(newer(&format!(r#"{{"tag_name": "{tag}"}}"#), "1.0.9"), Ok(None), "{tag}");
        }
    }

    #[test]
    fn an_answer_that_is_none_is_no_version() {
        for tag in ["", "v", "v2", "v2.0", "v2.0.0.1", "v2.0.x", "v2.0.-1", "v2.0.99999999999", "v2.0.0-beta"] {
            assert_eq!(newer(&format!(r#"{{"tag_name": "{tag}"}}"#), "1.0.9"), Err(()), "{tag}");
        }
        for answer in ["", "<html>", "[]", "{}", r#"{"tag_name": 2}"#, r#"{"message": "rate limit"}"#] {
            assert_eq!(newer(answer, "1.0.9"), Err(()), "{answer}");
        }
        assert!(numbers(MINE).is_some());
    }

    #[test]
    fn only_a_file_that_can_be_checked_is_taken() {
        let sha = "7f".repeat(32);
        let mine = file_name("2.0.0");
        let file = |name: &str, size: &str, digest: &str| {
            let file = format!(r#"{{"name": "{name}", "size": {size}, "digest": "{digest}"}}"#);
            let other = r#"{"name": "readme.txt", "size": 1}"#;
            let answer = format!(r#"{{"tag_name": "v2.0.0", "assets": [{other}, {file}]}}"#);
            newer(&answer, "1.0.9").unwrap().unwrap().file
        };
        let good = format!("sha256:{sha}");
        assert_eq!(file(&mine, "2240000", &good), Some(Published { size: 2240000, sha: [0x7f; 32] }));
        assert_eq!(file("GlassTopBar-v1.0.0-windows-x64.exe", "2240000", &good), None);
        for size in ["0", "-1", "99999999999", "null"] {
            assert_eq!(file(&mine, size, &good), None, "{size}");
        }
        for digest in ["", &*sha, "sha256:7f", "sha512:7f", &good.replace('f', "g"), &good.replace("7f7f", "é7f")] {
            assert_eq!(file(&mine, "9", digest), None, "{digest}");
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glass-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_the_file_that_was_published_is_kept() {
        let dir = folder("keep");
        let abc = hash(b"abc").unwrap();
        assert_eq!((abc[0], abc[1], abc[31]), (0xba, 0x78, 0xad));
        let new = dir.join("app.new");
        for wrong in ["", "ab", "abd", "abcd", "<html>404</html>"] {
            assert!(keep(&new, wrong.as_bytes(), &abc).is_err() && !new.exists(), "{wrong}");
        }
        keep(&new, b"abc", &abc).unwrap();
        assert_eq!(fs::read(&new).unwrap(), b"abc");
        assert!(keep(&dir.join("no such folder").join("x"), b"abc", &abc).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_version_takes_its_place_and_the_one_before_comes_back() {
        let dir = folder("swap");
        // The version is in the name people download.
        let exe = dir.join("GlassTopBar-v1.3.7-windows-x64.exe");
        let (new, old) = (beside(&exe, "new"), beside(&exe, "old"));
        assert_eq!(beside(&old, "exe"), exe);
        for (file, text) in [(&exe, "one"), (&new, "two"), (&old, "one")] {
            fs::write(file, text).unwrap();
        }
        take_place(&new, &exe).unwrap();
        assert_eq!((fs::read_to_string(&exe).unwrap().as_str(), new.exists()), ("two", false));
        take_place(&old, &exe).unwrap();
        assert_eq!((fs::read_to_string(&exe).unwrap().as_str(), old.exists()), ("one", false));
        // Whatever is missing, the app stays where it is.
        assert!(take_place(&new, &exe).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "one");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_program_that_still_runs_is_replaced_all_the_same() {
        let dir = folder("runs");
        let exe = dir.join("app.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        fs::write(dir.join("app.new"), "two").unwrap();
        let mut runs = Command::new(&exe).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let done = take_place(&dir.join("app.new"), &exe);
        let there = fs::read(&exe).unwrap();
        runs.kill().unwrap();
        runs.wait().unwrap();
        assert!(done.is_ok() && there == b"two", "{done:?}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_version_that_fails_is_told_from_one_that_was_closed() {
        let ends = |code: &str| Command::new("cmd").args(["/c", "exit", code]).spawn().unwrap();
        assert!(!comes_up(ends("3"), || None), "it failed");
        assert!(comes_up(ends("0"), || None), "somebody closed it");
        let app = ends("1");
        let own = app.id();
        assert!(!comes_up(app, || Some(own)), "it had a bar, and died");
    }
}
