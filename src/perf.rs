use crate::config::AppConfig;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct HardwareProfile {
    pub detected_refresh_hz: u32,
    #[allow(dead_code)]
    pub effective_fps_target: u32,
    #[allow(dead_code)]
    pub effective_hit_test_hz: u32,
    pub cpu_cores: u32,
    pub total_ram_gb: f32,
    pub app_ram_mb: f32,
}

pub struct PerfState {
    pub detected_refresh_hz: u32,
    pub hit_test_hz: Arc<AtomicU32>,
}

impl PerfState {
    pub fn new(cfg: &AppConfig) -> Self {
        let detected = detect_monitor_refresh_hz();
        let initial_hit_hz = resolve_hit_test_hz(detected, cfg.hit_test_hz, cfg.target_fps);
        Self {
            detected_refresh_hz: detected,
            hit_test_hz: Arc::new(AtomicU32::new(initial_hit_hz)),
        }
    }

    pub fn update_from_config(&self, cfg: &AppConfig) {
        let next_hz = resolve_hit_test_hz(self.detected_refresh_hz, cfg.hit_test_hz, cfg.target_fps);
        self.hit_test_hz.store(next_hz, Ordering::Relaxed);
    }

    pub fn profile(&self, cfg: &AppConfig) -> HardwareProfile {
        let (total_ram_gb, _) = read_system_memory_gb();
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(4);

        HardwareProfile {
            detected_refresh_hz: self.detected_refresh_hz,
            effective_fps_target: resolve_fps_target(self.detected_refresh_hz, cfg.target_fps),
            effective_hit_test_hz: self.hit_test_hz.load(Ordering::Relaxed),
            cpu_cores,
            total_ram_gb,
            app_ram_mb: read_app_ram_mb(),
        }
    }
}

pub fn resolve_fps_target(detected_hz: u32, configured_target: u32) -> u32 {
    if configured_target == 0 {
        detected_hz.clamp(60, 500)
    } else {
        configured_target.clamp(30, 500)
    }
}

/// How many display refreshes each frame lasts: as many as keep the rate within a tenth of the
/// target (90 fps on 165 Hz: 2 refreshes = 82.5 fps, not all 165).
pub fn refreshes_per_frame(refresh_hz: u32, target_hz: u32) -> u32 {
    (refresh_hz * 10 / (target_hz.max(1) * 9)).max(1)
}

pub fn resolve_hit_test_hz(detected_hz: u32, configured_hit_hz: u32, configured_fps: u32) -> u32 {
    if configured_hit_hz > 0 {
        return configured_hit_hz.clamp(30, 500);
    }
    resolve_fps_target(detected_hz, configured_fps).clamp(60, 360)
}

/// When to wake for an animation frame that should reach the screen `frames` refreshes after
/// the one about to be drawn now, when every frame stays at least `interval` refreshes on screen
/// (the present waits for that): just after the refresh `interval` before it, so the frame has
/// almost all of that time to be drawn. Follows DWM's own refresh clock, so frames don't drift
/// against the display (a timer alone lands them 2 or 3, 5 or 6 refreshes apart in turn).
/// `None` without DWM timing, or when DWM follows another display than the one the window is on
/// (its refreshes are then not the ones `frames` counts).
pub fn next_frame_wake(frames: u64, interval: u64, refresh_hz: u32) -> Option<std::time::Instant> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

    let mut info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    let (mut now, mut freq) = (0i64, 0i64);
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut info).ok()?;
        QueryPerformanceCounter(&mut now).ok()?;
        QueryPerformanceFrequency(&mut freq).ok()?;
    }
    let period = info.qpcRefreshPeriod as i64;
    if period <= 0 || freq <= 0 {
        return None;
    }
    let dwm_hz = freq as f64 / period as f64;
    if (dwm_hz - refresh_hz as f64).abs() > refresh_hz as f64 * 0.05 {
        return None;
    }
    let vblank = info.qpcVBlank as i64;
    // The refresh the frame drawn now shows on: the next one, but not before the last frame has
    // been up for `interval` refreshes. Then `frames` refreshes later.
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_SHOWN: AtomicI64 = AtomicI64::new(0);
    let next = vblank + ((now - vblank).div_euclid(period) + 1) * period;
    let held = LAST_SHOWN.load(Ordering::Relaxed) + interval.max(1) as i64 * period;
    let shown = if held > next && held - next < 4 * period {
        held
    } else {
        next
    };
    LAST_SHOWN.store(shown, Ordering::Relaxed);
    let target = shown + frames.max(1) as i64 * period;
    let wake = target - interval.clamp(1, frames.max(1)) as i64 * period + period / 5;
    let us = ((wake - now).max(0) as f64 * 1_000_000.0 / freq as f64) as u64;
    Some(std::time::Instant::now() + std::time::Duration::from_micros(us))
}

/// Detects the primary monitor's native refresh rate using DWM + GDI EnumDisplaySettingsW.
pub fn detect_monitor_refresh_hz() -> u32 {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    };

    let mut gdi_hz: u32 = 0;
    unsafe {
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm).as_bool()
            && (30..=1000).contains(&dm.dmDisplayFrequency)
        {
            gdi_hz = dm.dmDisplayFrequency;
        }
    }

    let mut dwm_hz: u32 = 0;
    unsafe {
        let mut info = DWM_TIMING_INFO {
            cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        if DwmGetCompositionTimingInfo(HWND::default(), &mut info).is_ok()
            && info.rateRefresh.uiDenominator > 0
        {
            let hz = (info.rateRefresh.uiNumerator as f64
                / info.rateRefresh.uiDenominator as f64)
                .round() as u32;
            if (30..=1000).contains(&hz) {
                dwm_hz = hz;
            }
        }
    }

    let best = gdi_hz.max(dwm_hz);
    if best >= 30 {
        best
    } else {
        60
    }
}

/// Detects the native refresh rate of the specific monitor containing `hwnd` (multi-monitor aware).
pub fn detect_monitor_refresh_hz_for_window(hwnd: windows::Win32::Foundation::HWND) -> u32 {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
        MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };

    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _).as_bool() {
            let mut dm = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool()
                && (30..=1000).contains(&dm.dmDisplayFrequency)
            {
                return dm.dmDisplayFrequency;
            }
        }
    }
    detect_monitor_refresh_hz()
}

pub fn read_system_memory_gb() -> (f32, f32) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut mem).is_ok() && mem.ullTotalPhys > 0 {
            let gb = 1024.0 * 1024.0 * 1024.0;
            let total = ((mem.ullTotalPhys as f64 / gb) * 10.0).round() as f32 / 10.0;
            let used = (((mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys)) as f64 / gb) * 10.0)
                .round() as f32
                / 10.0;
            return (total, used);
        }
    }
    (0.0, 0.0)
}

/// Reads the TRUE 100% total working-set RAM (MB) of Dynamic Rust (single native process!).
pub fn read_app_ram_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .as_bool()
        {
            let mb = pmc.WorkingSetSize as f64 / (1024.0 * 1024.0);
            return ((mb * 10.0).round() as f32) / 10.0;
        }
    }
    0.0
}

pub fn trim_process_working_set() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

/// Persistent Win32 high-resolution waitable timer (Windows 10 1803+) for sub-ms
/// 144Hz / 240Hz / 360Hz frame & hit-test pacing without global `timeBeginPeriod`.
pub struct HighResTimer {
    handle: Option<windows::Win32::Foundation::HANDLE>,
}

impl HighResTimer {
    pub fn new() -> Self {
        use windows::Win32::System::Threading::{
            CreateWaitableTimerExW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
        };
        const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
            .ok()
            .filter(|h| !h.is_invalid())
            .or_else(|| {
                CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS)
                    .ok()
                    .filter(|h| !h.is_invalid())
            })
        };
        Self { handle }
    }

    pub fn raw_handle(&self) -> Option<windows::Win32::Foundation::HANDLE> {
        self.handle
    }

    pub fn arm_us(&self, us: u64) -> bool {
        use windows::Win32::System::Threading::SetWaitableTimer;
        if let Some(h) = self.handle {
            let due_time: i64 = -((us.max(500) as i64) * 10);
            unsafe {
                return SetWaitableTimer(h, &due_time, 0, None, None, false).is_ok();
            }
        }
        false
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rate_stays_near_the_one_asked_for() {
        // 90 on 165 Hz ran at 165: twice the frames, twice the GPU work.
        assert_eq!(refreshes_per_frame(165, 90), 2);
        assert_eq!(refreshes_per_frame(165, 60), 3);
        assert_eq!(refreshes_per_frame(165, 120), 1);
        assert_eq!(refreshes_per_frame(165, 165), 1);
        assert_eq!(refreshes_per_frame(144, 60), 2);
        assert_eq!(refreshes_per_frame(240, 60), 4);
        assert_eq!(refreshes_per_frame(60, 60), 1);
        assert_eq!(refreshes_per_frame(60, 240), 1);
    }
}
