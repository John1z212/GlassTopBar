// GlassTopBar: Windows' own toast banners off while the app shows notifications itself.
//
// On current Windows 11 the per-app "Show notification banners" setting lives in the
// notification platform's database (`wpndatabase.db`, `HandlerSettings` key `s:banner`), owned
// by the user's WpnUserService; the old registry `ShowBanner` value is not read any more. The
// service only reads the database when it starts, so a change is made by stopping the service
// (user rights are enough), writing the rows and starting it again (well under a second).
//
// Every app's banners go off (apps that appear later too: the registry gets a key for each app
// on its first notification, which wakes this thread). Every change is journaled before it is
// made; the app puts the banners back when it exits or the user turns its notifications off,
// and a watchdog process does it after a crash. Only rows still as this app left them are
// restored, so a change the user makes in Settings meanwhile is kept.

use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{s, w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Registry::{
    RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
    KEY_READ, REG_NOTIFY_CHANGE_NAME,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
    QueryServiceStatus, StartServiceW, ENUM_SERVICE_STATUS_PROCESSW, SC_ENUM_PROCESS_INFO,
    ENUM_SERVICE_TYPE, SC_HANDLE, SERVICE_ACTIVE, SERVICE_RUNNING, SERVICE_STATUS,
    SERVICE_STOPPED,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, OpenProcess, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};

const NOTIF_SETTINGS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
const BANNER_KEY: &str = "s:banner";
/// A full re-check now and then, in case an app's registry key was not where it was expected.
const RESCAN_MS: u32 = 10 * 60 * 1000;
/// Until the next try when Windows' banners could not be put back.
const RETRY_MS: u32 = 10 * 1000;

// ---------------------------------------------------------------- control

pub struct GuardCtrl {
    want: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    wake: isize,
    join: Option<std::thread::JoinHandle<()>>,
}

pub fn start(on: bool) -> GuardCtrl {
    let want = Arc::new(AtomicBool::new(on));
    let quit = Arc::new(AtomicBool::new(false));
    let wake = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
        .map(|h| h.0 as isize)
        .unwrap_or(0);
    let join = (wake != 0)
        .then(|| {
            let (want, quit) = (want.clone(), quit.clone());
            std::thread::Builder::new()
                .name("banner-guard".to_string())
                .stack_size(256 * 1024)
                .spawn(move || run(want, quit, wake))
                .ok()
        })
        .flatten();
    GuardCtrl { want, quit, wake, join }
}

impl GuardCtrl {
    pub fn set(&self, on: bool) {
        if self.want.swap(on, Ordering::AcqRel) != on {
            self.signal();
        }
    }

    /// Banners back on (if they were off) and the thread ended.
    pub fn shutdown(&mut self) {
        let Some(join) = self.join.take() else { return };
        self.quit.store(true, Ordering::Release);
        self.signal();
        let _ = join.join();
        unsafe {
            let _ = CloseHandle(HANDLE(self.wake as *mut _));
        }
    }

    fn signal(&self) {
        unsafe {
            let _ = SetEvent(HANDLE(self.wake as *mut _));
        }
    }
}

fn run(want: Arc<AtomicBool>, quit: Arc<AtomicBool>, wake: isize) {
    // A journal left behind (a crash its watchdog did not get to, or a run being replaced):
    // those banners are still off, and its values are the ones to restore, now or later.
    let journal = read_journal().map(|(_, entries)| entries).unwrap_or_default();
    let mut g = Guard { journal, ..Default::default() };
    let wake = HANDLE(wake as *mut _);
    loop {
        let stop = quit.load(Ordering::Acquire);
        let on = want.load(Ordering::Acquire) && !stop;
        // Off, but Windows' banners could not be put back: once more.
        if on != g.on || (!on && !g.journal.is_empty()) {
            if on {
                g.enable();
            } else {
                g.disable();
            }
        }
        if stop {
            break;
        }
        let mut handles = vec![wake];
        if let Some(ev) = g.reg_event {
            handles.push(ev);
        }
        let wait = match (g.on, g.journal.is_empty()) {
            (true, _) => RESCAN_MS,
            (false, true) => INFINITE,
            (false, false) => RETRY_MS,
        };
        let r = unsafe { WaitForMultipleObjects(&handles, false, wait) };
        if !g.on {
            continue;
        }
        if r.0 == WAIT_OBJECT_0.0 + 1 {
            // A new app's first notification: its database rows are written around the same
            // time as its registry key, so give them a moment.
            std::thread::sleep(Duration::from_millis(1500));
            g.scan();
            g.arm();
        } else if r.0 != WAIT_OBJECT_0.0 {
            g.scan();
        }
    }
    g.close_watch();
}

// ---------------------------------------------------------------- guard

/// A banner setting this app turned off: (handler row, app id, value before).
#[derive(Clone, PartialEq)]
struct Entry {
    id: i64,
    app: String,
    prev: i64,
}

#[derive(Default)]
struct Guard {
    on: bool,
    journal: Vec<Entry>,
    reg_root: Option<HKEY>,
    reg_event: Option<HANDLE>,
}

impl Guard {
    fn enable(&mut self) {
        self.on = true;
        if !self.journal.is_empty() {
            write_journal(&self.journal);
        }
        spawn_watchdog();
        self.scan();
        self.arm();
    }

    fn disable(&mut self) {
        self.on = false;
        self.close_watch();
        if self.journal.is_empty() {
            let _ = std::fs::remove_file(journal_path());
            return;
        }
        if restore(&self.journal) {
            self.journal.clear();
            let _ = std::fs::remove_file(journal_path());
        }
    }

    /// Banners off for every app that has them on and is not in the journal yet.
    fn scan(&mut self) {
        let Some(rows) = Db::open(true).and_then(|db| db.banner_rows()) else { return };
        let fresh: Vec<Entry> = rows
            .into_iter()
            .filter(|(id, app, v)| *v != 0 && !self.journal.iter().any(|j| j.id == *id && j.app == *app))
            .map(|(id, app, prev)| Entry { id, app, prev })
            .collect();
        if fresh.is_empty() {
            return;
        }
        // Journaled before anything changes, so nothing is ever changed without a record.
        self.journal.extend(fresh.iter().cloned());
        write_journal(&self.journal);
        let changes: Vec<Change> = fresh.iter().map(|e| (e.id, e.app.as_str(), e.prev, 0)).collect();
        if !apply(&changes) {
            // Nothing was written: forget them (the next scan tries again).
            self.journal.retain(|j| !fresh.contains(j));
            write_journal(&self.journal);
        }
    }

    /// Wakes the thread when a key is added under the notification settings (a new app).
    fn arm(&mut self) {
        unsafe {
            if self.reg_root.is_none() {
                let mut root = HKEY::default();
                if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(NOTIF_SETTINGS), 0, KEY_NOTIFY | KEY_READ, &mut root).is_err() {
                    return;
                }
                self.reg_root = Some(root);
            }
            if self.reg_event.is_none() {
                self.reg_event = CreateEventW(None, false, false, PCWSTR::null()).ok();
            }
            if let (Some(root), Some(ev)) = (self.reg_root, self.reg_event) {
                let _ = RegNotifyChangeKeyValue(root, true, REG_NOTIFY_CHANGE_NAME, ev, true);
            }
        }
    }

    fn close_watch(&mut self) {
        unsafe {
            if let Some(root) = self.reg_root.take() {
                let _ = RegCloseKey(root);
            }
            if let Some(ev) = self.reg_event.take() {
                let _ = CloseHandle(ev);
            }
        }
    }
}

/// Puts back what the journal says, where the setting is still off.
fn restore(entries: &[Entry]) -> bool {
    let changes: Vec<Change> = entries.iter().map(|e| (e.id, e.app.as_str(), 0, e.prev)).collect();
    apply(&changes)
}

// ---------------------------------------------------------------- journal + watchdog

fn journal_path() -> PathBuf {
    crate::config::app_data_dir().join("banner_guard.txt")
}

fn write_journal(entries: &[Entry]) {
    let mut s = format!("owner={}\n", unsafe { GetCurrentProcessId() });
    for e in entries {
        s.push_str(&format!("{}\t{}\t{}\n", e.id, e.prev, e.app));
    }
    let p = journal_path();
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn read_journal() -> Option<(u32, Vec<Entry>)> {
    let s = std::fs::read_to_string(journal_path()).ok()?;
    let mut lines = s.lines();
    let owner = lines.next()?.strip_prefix("owner=")?.trim().parse().ok()?;
    let entries = lines
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let id = it.next()?.parse().ok()?;
            let prev = it.next()?.parse().ok()?;
            let app = it.next()?.to_string();
            Some(Entry { id, app, prev })
        })
        .collect();
    Some((owner, entries))
}

fn spawn_watchdog() {
    static SPAWNED: AtomicBool = AtomicBool::new(false);
    if SPAWNED.swap(true, Ordering::AcqRel) {
        return;
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(exe) = std::env::current_exe() {
        let pid = unsafe { GetCurrentProcessId() };
        let _ = std::process::Command::new(exe)
            .args(["--banner-watchdog", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

/// `--banner-watchdog <pid>`: the process to wait for.
pub fn watchdog_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != "--banner-watchdog" {
        return None;
    }
    args.next()?.parse().ok()
}

/// Waits for the app to exit, then turns the Windows banners back on if it couldn't (crash).
pub fn run_banner_watchdog(pid: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
    }
    crate::popup_veil::give_back_all(pid);
    if let Some((owner, entries)) = read_journal() {
        if owner == pid && (entries.is_empty() || restore(&entries)) {
            let _ = std::fs::remove_file(journal_path());
        }
    }
}

// ---------------------------------------------------------------- database

/// (handler row, app id, value expected now, value to write)
type Change<'a> = (i64, &'a str, i64, i64);

/// Writes the changes with the service stopped (it reads the database only when it starts).
fn apply(changes: &[Change]) -> bool {
    if changes.is_empty() {
        return true;
    }
    let Some(svc) = Service::find() else { return false };
    if !svc.stop() {
        svc.start();
        return false;
    }
    let ok = Db::open(false).is_some_and(|db| db.update(changes));
    svc.start();
    ok
}

fn db_path() -> Option<CString> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    CString::new(format!("{local}\\Microsoft\\Windows\\Notifications\\wpndatabase.db")).ok()
}

/// Changes whenever Windows writes to the notification database (a toast came or went): tells
/// cheaply whether the toasts are worth reading again. `None` when it can't be told.
pub fn db_stamp() -> Option<[(std::time::SystemTime, u64); 2]> {
    let stamp = |ext: &str| {
        let m = std::fs::metadata(format!("{}{ext}", db_path()?.to_str().ok()?)).ok()?;
        Some((m.modified().ok()?, m.len()))
    };
    Some([stamp("")?, stamp("-wal")?])
}

/// A toast that is still in the notification center.
pub struct Toast {
    pub app: String,
    pub tag: String,
    pub xml: String,
}

pub fn toast(id: u32) -> Option<Toast> {
    Db::open(true)?.toast(id)
}

type Handle = *mut c_void;

/// The SQLite that ships with Windows (`winsqlite3.dll`), loaded when first needed.
struct Sqlite {
    open: unsafe extern "system" fn(*const c_char, *mut Handle, i32, *const c_char) -> i32,
    close: unsafe extern "system" fn(Handle) -> i32,
    busy_timeout: unsafe extern "system" fn(Handle, i32) -> i32,
    prepare: unsafe extern "system" fn(Handle, *const c_char, i32, *mut Handle, *mut *const c_char) -> i32,
    step: unsafe extern "system" fn(Handle) -> i32,
    reset: unsafe extern "system" fn(Handle) -> i32,
    finalize: unsafe extern "system" fn(Handle) -> i32,
    bind_int64: unsafe extern "system" fn(Handle, i32, i64) -> i32,
    bind_text: unsafe extern "system" fn(Handle, i32, *const c_char, i32, isize) -> i32,
    column_int64: unsafe extern "system" fn(Handle, i32) -> i64,
    column_text: unsafe extern "system" fn(Handle, i32) -> *const u8,
    column_bytes: unsafe extern "system" fn(Handle, i32) -> i32,
}

const SQLITE_OK: i32 = 0;
const SQLITE_ROW: i32 = 100;
const SQLITE_DONE: i32 = 101;
const SQLITE_OPEN_READONLY: i32 = 0x01;
const SQLITE_OPEN_READWRITE: i32 = 0x02;
/// `SQLITE_TRANSIENT`: SQLite copies bound text.
const SQLITE_TRANSIENT: isize = -1;

// Each target type is the `Sqlite` field the macro fills in.
#[allow(clippy::missing_transmute_annotations)]
fn sqlite() -> Option<&'static Sqlite> {
    static LIB: OnceLock<Option<Sqlite>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let m = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        macro_rules! f {
            ($name:literal) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(GetProcAddress(m, s!($name))?)
            };
        }
        Some(Sqlite {
            open: f!("sqlite3_open_v2"),
            close: f!("sqlite3_close"),
            busy_timeout: f!("sqlite3_busy_timeout"),
            prepare: f!("sqlite3_prepare_v2"),
            step: f!("sqlite3_step"),
            reset: f!("sqlite3_reset"),
            finalize: f!("sqlite3_finalize"),
            bind_int64: f!("sqlite3_bind_int64"),
            bind_text: f!("sqlite3_bind_text"),
            column_int64: f!("sqlite3_column_int64"),
            column_text: f!("sqlite3_column_text"),
            column_bytes: f!("sqlite3_column_bytes"),
        })
    })
    .as_ref()
}

struct Db {
    lib: &'static Sqlite,
    db: Handle,
}

struct Stmt<'a> {
    db: &'a Db,
    st: Handle,
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            (self.lib.close)(self.db);
        }
    }
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        unsafe {
            (self.db.lib.finalize)(self.st);
        }
    }
}

impl Db {
    fn open(read_only: bool) -> Option<Db> {
        let lib = sqlite()?;
        let path = db_path()?;
        let mut db: Handle = std::ptr::null_mut();
        let flags = if read_only { SQLITE_OPEN_READONLY } else { SQLITE_OPEN_READWRITE };
        let r = unsafe { (lib.open)(path.as_ptr(), &mut db, flags, std::ptr::null()) };
        let db = Db { lib, db };
        if r != SQLITE_OK || db.db.is_null() {
            return None;
        }
        unsafe {
            (lib.busy_timeout)(db.db, 3000);
        }
        Some(db)
    }

    fn prepare(&self, sql: &str) -> Option<Stmt<'_>> {
        let sql = CString::new(sql).ok()?;
        let mut st: Handle = std::ptr::null_mut();
        let r = unsafe { (self.lib.prepare)(self.db, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) };
        let st = Stmt { db: self, st };
        (r == SQLITE_OK && !st.st.is_null()).then_some(st)
    }

    fn exec(&self, sql: &str) -> bool {
        self.prepare(sql).is_some_and(|st| unsafe { (self.lib.step)(st.st) } == SQLITE_DONE)
    }

    /// Every app's banner setting: (handler row, app id, value).
    fn banner_rows(&self) -> Option<Vec<(i64, String, i64)>> {
        let st = self.prepare(
            "SELECT h.RecordId, h.PrimaryId, s.Value FROM HandlerSettings s \
             JOIN NotificationHandler h ON h.RecordId = s.HandlerId WHERE s.SettingKey = ?1",
        )?;
        let key = CString::new(BANNER_KEY).ok()?;
        let mut out = Vec::new();
        unsafe {
            (self.lib.bind_text)(st.st, 1, key.as_ptr(), -1, SQLITE_TRANSIENT);
            loop {
                match (self.lib.step)(st.st) {
                    SQLITE_ROW => {
                        let id = (self.lib.column_int64)(st.st, 0);
                        let p = (self.lib.column_text)(st.st, 1);
                        let n = (self.lib.column_bytes)(st.st, 1).max(0) as usize;
                        let app = if p.is_null() {
                            String::new()
                        } else {
                            String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned()
                        };
                        out.push((id, app, (self.lib.column_int64)(st.st, 2)));
                    }
                    SQLITE_DONE => break,
                    _ => return None,
                }
            }
        }
        Some(out)
    }

    fn toast(&self, id: u32) -> Option<Toast> {
        let st = self.prepare(
            "SELECT h.PrimaryId, n.Tag, n.Payload FROM Notification n \
             JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 AND n.Type = 'toast'",
        )?;
        unsafe {
            (self.lib.bind_int64)(st.st, 1, id as i64);
            if (self.lib.step)(st.st) != SQLITE_ROW {
                return None;
            }
            let text = |col: i32| {
                let p = (self.lib.column_text)(st.st, col);
                let n = (self.lib.column_bytes)(st.st, col).max(0) as usize;
                (!p.is_null()).then(|| String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned())
            };
            Some(Toast { app: text(0)?, tag: text(1).unwrap_or_default(), xml: text(2)? })
        }
    }

    /// One transaction; a row is written only if it still belongs to the same app and still
    /// holds the expected value.
    fn update(&self, changes: &[Change]) -> bool {
        if !self.exec("BEGIN IMMEDIATE") {
            return false;
        }
        let ok = (|| {
            let st = self.prepare(
                "UPDATE HandlerSettings SET Value = ?1 WHERE SettingKey = ?2 AND HandlerId = ?3 \
                 AND Value = ?4 AND HandlerId IN \
                 (SELECT RecordId FROM NotificationHandler WHERE PrimaryId = ?5)",
            )?;
            let key = CString::new(BANNER_KEY).ok()?;
            for (id, app, from, to) in changes {
                let app = CString::new(*app).ok()?;
                unsafe {
                    (self.lib.reset)(st.st);
                    (self.lib.bind_int64)(st.st, 1, *to);
                    (self.lib.bind_text)(st.st, 2, key.as_ptr(), -1, SQLITE_TRANSIENT);
                    (self.lib.bind_int64)(st.st, 3, *id);
                    (self.lib.bind_int64)(st.st, 4, *from);
                    (self.lib.bind_text)(st.st, 5, app.as_ptr(), -1, SQLITE_TRANSIENT);
                    if (self.lib.step)(st.st) != SQLITE_DONE {
                        return None;
                    }
                }
            }
            Some(())
        })()
        .is_some();
        if ok && self.exec("COMMIT") {
            return true;
        }
        self.exec("ROLLBACK");
        false
    }
}

// ---------------------------------------------------------------- service

/// This user's notification service (`WpnUserService_<id>`, one per signed-in user).
struct Service {
    scm: SC_HANDLE,
    svc: SC_HANDLE,
}

const SC_MANAGER_CONNECT: u32 = 0x0001;
const SC_MANAGER_ENUMERATE_SERVICE: u32 = 0x0004;
const SERVICE_QUERY_STATUS: u32 = 0x0004;
const SERVICE_START: u32 = 0x0010;
const SERVICE_STOP: u32 = 0x0020;
const SERVICE_CONTROL_STOP: u32 = 0x0001;

impl Drop for Service {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.svc);
            let _ = CloseServiceHandle(self.scm);
        }
    }
}

impl Service {
    fn find() -> Option<Service> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).ok()?;
            let name = Self::running_instance(scm);
            let svc = name.and_then(|n| OpenServiceW(scm, &HSTRING::from(n), SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP).ok());
            match svc {
                Some(svc) => Some(Service { scm, svc }),
                None => {
                    let _ = CloseServiceHandle(scm);
                    None
                }
            }
        }
    }

    /// The running `WpnUserService_*` whose process is in this session.
    unsafe fn running_instance(scm: SC_HANDLE) -> Option<String> {
        let mut my_session = 0u32;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut my_session).ok()?;
        let mut buf = vec![0u8; 64 * 1024];
        for _ in 0..3 {
            let (mut needed, mut count, mut resume) = (0u32, 0u32, 0u32);
            let r = EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                ENUM_SERVICE_TYPE(0x3FF),
                SERVICE_ACTIVE,
                Some(buf.as_mut_slice()),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            );
            if r.is_err() && needed as usize > buf.len() {
                buf = vec![0u8; needed as usize + 4096];
                continue;
            }
            let list = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
            for s in list {
                let name = pwstr(s.lpServiceName);
                if !name.starts_with("WpnUserService_") {
                    continue;
                }
                let mut session = u32::MAX;
                let pid = s.ServiceStatusProcess.dwProcessId;
                if ProcessIdToSessionId(pid, &mut session).is_ok() && session == my_session {
                    return Some(name);
                }
            }
            return None;
        }
        None
    }

    fn state(&self) -> u32 {
        let mut st = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(self.svc, &mut st) }.map_or(0, |_| st.dwCurrentState.0)
    }

    fn wait_for(&self, state: u32) -> bool {
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if self.state() == state {
                return true;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        false
    }

    fn stop(&self) -> bool {
        let mut st = SERVICE_STATUS::default();
        unsafe {
            let _ = ControlService(self.svc, SERVICE_CONTROL_STOP, &mut st);
        }
        self.wait_for(SERVICE_STOPPED.0)
    }

    fn start(&self) {
        if self.state() == SERVICE_RUNNING.0 {
            return;
        }
        unsafe {
            let _ = StartServiceW(self.svc, None);
        }
        self.wait_for(SERVICE_RUNNING.0);
    }
}

fn pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}
