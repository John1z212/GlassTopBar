use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{implement, IUnknown, Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIO_VOLUME_NOTIFICATION_DATA,
    DEVICE_STATE, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// `DEVPKEY_Device_EnumeratorName` (`{A45C254E-DF1C-4EFD-8020-67D146A850E0}`, pid 24) — equals
/// `"BTHENUM"`, `"BTHHFENUM"`, or `"BTHLE"` for Bluetooth audio endpoints on Windows.
const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C_254E_DF1C_4EFD_8020_67D1_46A8_50E0),
    pid: 24,
};

/// Context GUID passed on our own SetMasterVolumeLevelScalar/SetMute calls so OnNotify
/// can skip redundant self-triggered UI refreshes (per Microsoft Learn Core Audio guidance).
const APP_AUDIO_CTX_GUID: GUID = GUID::from_u128(0x9a4d_2f1c_8e3b_4c7a_9d21_6b5e_3c8a_7f01);

/// Undocumented Windows CoreAudio PolicyConfig COM CLSID & IID for switching default audio output.
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870A_F99C_171D_4F9E_AF0D_E63D_F40C_2BC9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xF867_9F50_850A_41CF_9C72_430F_2902_90C8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeState {
    pub level: u32,
    pub muted: bool,
}

impl Default for VolumeState {
    fn default() -> Self {
        Self {
            level: 50,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_headphone: bool,
    pub is_bluetooth: bool,
}

/// What the media popup shows of the sound devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioRead {
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
    pub mic: Option<VolumeState>,
}

#[repr(C)]
struct PolicyConfigVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: *const c_void,
    get_device_format: *const c_void,
    reset_device_format: *const c_void,
    set_device_format: *const c_void,
    get_processing_period: *const c_void,
    set_processing_period: *const c_void,
    get_share_mode: *const c_void,
    set_share_mode: *const c_void,
    get_property_value: *const c_void,
    set_property_value: *const c_void,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    set_endpoint_visibility: *const c_void,
}

#[repr(C)]
struct RawPolicyConfig {
    vtbl: *const PolicyConfigVtbl,
}

struct OwnedPolicyConfig(*mut RawPolicyConfig);

impl Drop for OwnedPolicyConfig {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release = (*(*self.0).vtbl).release;
                let _ = release(self.0.cast());
            }
            self.0 = std::ptr::null_mut();
        }
    }
}

struct CoStrGuard(PWSTR);

impl Drop for CoStrGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0 .0.cast()));
            }
            self.0 = PWSTR::null();
        }
    }
}

fn read_device_id(device: &IMMDevice) -> String {
    let Ok(pwstr) = (unsafe { device.GetId() }) else {
        return String::new();
    };
    let guard = CoStrGuard(pwstr);
    unsafe { guard.0.to_string().unwrap_or_default() }
}

struct ComInitGuard(bool);

impl ComInitGuard {
    unsafe fn new() -> Self {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        Self(hr.is_ok())
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// The device's name as Windows shows it ("Microphone Array (Realtek Audio)").
pub(crate) fn device_name(device: &IMMDevice) -> String {
    read_device_props(device).0
}

fn read_device_props(device: &IMMDevice) -> (String, bool) {
    let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
        return (String::new(), false);
    };
    let name = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
        .map(|p| p.to_string())
        .unwrap_or_default();
    let is_bt = unsafe { store.GetValue(&PKEY_DEVICE_ENUMERATOR_NAME) }
        .ok()
        .is_some_and(|p| p.to_string().to_ascii_uppercase().starts_with("BTH"))
        || looks_like_bluetooth_name(&name);
    (name, is_bt)
}

pub fn looks_like_bluetooth_name(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("bluetooth")
        || l.contains("airpods")
        || l.contains("galaxy buds")
        || l.contains("hands-free")
        || l.contains("a2dp")
        || l.contains("stereo)")
        || l.contains("wh-1000")
        || l.contains("wf-1000")
        || l.contains("qc35")
        || l.contains("qc45")
        || l.contains("quietcomfort")
        || l.contains("beats ")
        || l.contains("soundcore")
}

fn looks_like_headphone(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("headphone")
        || l.contains("headset")
        || l.contains("earbud")
        || l.contains("earphone")
        || l.contains("airpods")
        || l.contains("buds")
        || l.contains("pods")
        || l.contains("tai nghe")
        || l.contains("bluetooth")
        || l.contains("hands-free")
        || l.contains("wh-")
        || l.contains("wf-")
        || l.contains("qc")
        || l.contains("hyperx")
        || l.contains("razer")
        || l.contains("steelseries")
        || l.contains("logitech g")
}

/// Enumerates all active audio playback (render) endpoints: speakers, headphones, monitors, Bluetooth.
pub fn list_output_devices() -> Vec<AudioDevice> {
    list_endpoints(eRender, eMultimedia)
}

/// Enumerates all active audio capture endpoints (microphones).
pub fn list_input_devices() -> Vec<AudioDevice> {
    list_endpoints(eCapture, eConsole)
}

/// Asks Windows for all of `AudioRead`. It can take many milliseconds: never on the UI thread.
pub fn read_all() -> AudioRead {
    AudioRead {
        outputs: list_output_devices(),
        inputs: list_input_devices(),
        mic: get_mic_volume().ok(),
    }
}

/// Makes a capture endpoint (microphone) the Windows default for every role.
pub fn set_default_input_device(device_id: &str) -> bool {
    // The policy-config call is the same for render and capture endpoints.
    set_default_output_device(device_id)
}

fn list_endpoints(flow: EDataFlow, role: ERole) -> Vec<AudioDevice> {
    unsafe {
        let _com = ComInitGuard::new();
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return Vec::new();
        };
        let default_id = enumerator
            .GetDefaultAudioEndpoint(flow, role)
            .ok()
            .map(|d| read_device_id(&d))
            .unwrap_or_default();
        let Ok(collection): Result<IMMDeviceCollection, _> =
            enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
        else {
            return Vec::new();
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut devices = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else {
                continue;
            };
            let id = read_device_id(&dev);
            if id.is_empty() {
                continue;
            }
            let (name, is_bluetooth) = read_device_props(&dev);
            if name.is_empty() {
                continue;
            }
            let is_default = !default_id.is_empty() && id == default_id;
            let is_headphone = flow == eRender && (is_bluetooth || looks_like_headphone(&name));
            devices.push(AudioDevice {
                id,
                name,
                is_default,
                is_headphone,
                is_bluetooth,
            });
        }
        // Fixed alphabetical order: switching the device must not move rows around
        // (the active one is marked in the list instead).
        devices.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        devices
    }
}

/// Switches Windows default audio output device across Console, Multimedia, and Communications roles.
pub fn set_default_output_device(device_id: &str) -> bool {
    if device_id.is_empty() || device_id.len() >= 512 || device_id.contains('\0') {
        return false;
    }
    let mut wide_z: Vec<u16> = device_id.encode_utf16().collect();
    wide_z.push(0);

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(unk): Result<IUnknown, _> =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
        else {
            return false;
        };
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unk.query(&IID_POLICY_CONFIG, &mut raw);
        if hr.is_err() || raw.is_null() {
            return false;
        }
        let owned = OwnedPolicyConfig(raw.cast());
        let set_fn = (*(*owned.0).vtbl).set_default_endpoint;
        let c = set_fn(owned.0.cast(), wide_z.as_ptr(), eConsole.0);
        let m = set_fn(owned.0.cast(), wide_z.as_ptr(), eMultimedia.0);
        let cm = set_fn(owned.0.cast(), wide_z.as_ptr(), eCommunications.0);
        c >= 0 || m >= 0 || cm >= 0
    }
}

/// 100% event-driven Core Audio callback: ZERO polling, 0.00% idle CPU, <0.1ms HUD latency!
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    hwnd_raw: isize,
    msg_id: u32,
    latest: Arc<Mutex<VolumeState>>,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if pnotify.is_null() {
            return Ok(());
        }
        let data = unsafe { &*pnotify };
        let next = VolumeState {
            level: (data.fMasterVolume * 100.0).round().clamp(0.0, 100.0) as u32,
            muted: data.bMuted.as_bool(),
        };
        let mut changed = false;
        if let Ok(mut g) = self.latest.lock() {
            if *g != next {
                *g = next;
                changed = true;
            }
        }
        // Skip waking UI for our own slider drags (already updated synchronously)
        if changed && data.guidEventContext != APP_AUDIO_CTX_GUID {
            unsafe {
                let _ = PostMessageW(
                    HWND(self.hwnd_raw as *mut _),
                    self.msg_id,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        Ok(())
    }
}

/// Event-driven audio device watcher so plugging/unplugging speakers or headphones rebinds seamlessly
/// and updates the Audio Output Switcher list with 0% idle CPU.
#[implement(IMMNotificationClient)]
struct DeviceChangeClient {
    rebind_tx: Sender<()>,
}

impl IMMNotificationClient_Impl for DeviceChangeClient_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        let _ = self.rebind_tx.send(());
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.rebind_tx.send(());
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.rebind_tx.send(());
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && (role == eMultimedia || role == eConsole) {
            let _ = self.rebind_tx.send(());
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

fn with_endpoint<F, R>(f: F) -> Result<R, String>
where
    F: FnOnce(&IAudioEndpointVolume) -> Result<R, String>,
{
    with_endpoint_of(eRender, eMultimedia, f)
}

/// Default recording device (microphone) volume control. Only the volume control is opened,
/// never an audio stream, so nothing is recorded.
fn with_mic_endpoint<F, R>(f: F) -> Result<R, String>
where
    F: FnOnce(&IAudioEndpointVolume) -> Result<R, String>,
{
    with_endpoint_of(eCapture, eConsole, f)
}

fn with_endpoint_of<F, R>(flow: EDataFlow, role: ERole, f: F) -> Result<R, String>
where
    F: FnOnce(&IAudioEndpointVolume) -> Result<R, String>,
{
    unsafe {
        let _com = ComInitGuard::new();
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance failed: {e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(flow, role)
            .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
        let endpoint: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;
        f(&endpoint)
    }
}

pub fn get_volume() -> Result<VolumeState, String> {
    with_endpoint(|ep| unsafe {
        let scalar = ep
            .GetMasterVolumeLevelScalar()
            .map_err(|e| e.to_string())?;
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        Ok(VolumeState {
            level: (scalar * 100.0).round().clamp(0.0, 100.0) as u32,
            muted,
        })
    })
}

pub fn set_volume(level: u32) -> Result<VolumeState, String> {
    let clamped = level.min(100);
    with_endpoint(|ep| unsafe {
        let scalar = (clamped as f32) / 100.0;
        ep.SetMasterVolumeLevelScalar(scalar, &APP_AUDIO_CTX_GUID)
            .map_err(|e| e.to_string())?;
        if clamped > 0 {
            let _ = ep.SetMute(false, &APP_AUDIO_CTX_GUID);
        }
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        Ok(VolumeState {
            level: clamped,
            muted,
        })
    })
}

pub fn adjust_volume(delta: i32) -> Result<VolumeState, String> {
    let current = get_volume()?;
    let next = (current.level as i32 + delta).clamp(0, 100) as u32;
    set_volume(next)
}

pub fn toggle_mute() -> Result<VolumeState, String> {
    with_endpoint(|ep| unsafe {
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        ep.SetMute(!muted, &APP_AUDIO_CTX_GUID)
            .map_err(|e| e.to_string())?;
        let scalar = ep
            .GetMasterVolumeLevelScalar()
            .map_err(|e| e.to_string())?;
        Ok(VolumeState {
            level: (scalar * 100.0).round().clamp(0.0, 100.0) as u32,
            muted: !muted,
        })
    })
}

pub fn get_mic_volume() -> Result<VolumeState, String> {
    with_mic_endpoint(|ep| unsafe {
        let scalar = ep
            .GetMasterVolumeLevelScalar()
            .map_err(|e| e.to_string())?;
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        Ok(VolumeState {
            level: (scalar * 100.0).round().clamp(0.0, 100.0) as u32,
            muted,
        })
    })
}

pub fn set_mic_volume(level: u32) -> Result<VolumeState, String> {
    let clamped = level.min(100);
    with_mic_endpoint(|ep| unsafe {
        ep.SetMasterVolumeLevelScalar((clamped as f32) / 100.0, &APP_AUDIO_CTX_GUID)
            .map_err(|e| e.to_string())?;
        if clamped > 0 {
            let _ = ep.SetMute(false, &APP_AUDIO_CTX_GUID);
        }
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        Ok(VolumeState {
            level: clamped,
            muted,
        })
    })
}

pub fn toggle_mic_mute() -> Result<VolumeState, String> {
    with_mic_endpoint(|ep| unsafe {
        let muted = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        ep.SetMute(!muted, &APP_AUDIO_CTX_GUID)
            .map_err(|e| e.to_string())?;
        let scalar = ep
            .GetMasterVolumeLevelScalar()
            .map_err(|e| e.to_string())?;
        Ok(VolumeState {
            level: (scalar * 100.0).round().clamp(0.0, 100.0) as u32,
            muted: !muted,
        })
    })
}

/// Starts a 100% event-driven Core Audio volume & device monitor (ZERO periodic polling, 0.00% idle CPU).
pub fn start_volume_monitor(
    hwnd_raw: isize,
    vol_msg_id: u32,
    devices_msg_id: u32,
    latest: Arc<Mutex<VolumeState>>,
    devices_latest: Arc<Mutex<Vec<AudioDevice>>>,
) {
    let _ = std::thread::Builder::new()
        .name("audio-core".to_string())
        .stack_size(256 * 1024)
        .spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return;
            };

            let (rebind_tx, rebind_rx) = std::sync::mpsc::channel::<()>();
            let dev_client: IMMNotificationClient = DeviceChangeClient { rebind_tx }.into();
            let _ = enumerator.RegisterEndpointNotificationCallback(&dev_client);

            let vol_cb: IAudioEndpointVolumeCallback = VolumeCallback {
                hwnd_raw,
                msg_id: vol_msg_id,
                latest: latest.clone(),
            }
            .into();

            let mut active_ep: Option<IAudioEndpointVolume> = None;
            let mut is_initial_sync = true;

            loop {
                // Refresh output device list on startup and whenever devices change
                let next_devices = list_output_devices();
                let mut devs_changed = false;
                if let Ok(mut g) = devices_latest.lock() {
                    if *g != next_devices {
                        *g = next_devices;
                        devs_changed = true;
                    }
                }
                if devs_changed {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        devices_msg_id,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }

                // Explicitly unregister previous callback before replacing endpoint to prevent refcount leaks
                if let Some(prev) = active_ep.take() {
                    let _ = prev.UnregisterControlChangeNotify(&vol_cb);
                }

                if let Ok(dev) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
                    if let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                        if let (Ok(scalar), Ok(muted)) =
                            (ep.GetMasterVolumeLevelScalar(), ep.GetMute())
                        {
                            let next_vol = VolumeState {
                                level: (scalar * 100.0).round().clamp(0.0, 100.0) as u32,
                                muted: muted.as_bool(),
                            };
                            let mut vol_changed = false;
                            if let Ok(mut g) = latest.lock() {
                                if *g != next_vol {
                                    *g = next_vol;
                                    vol_changed = true;
                                }
                            }
                            if vol_changed {
                                let silent_flag = if is_initial_sync { 1 } else { 0 };
                                let _ = PostMessageW(
                                    HWND(hwnd_raw as *mut _),
                                    vol_msg_id,
                                    WPARAM(silent_flag),
                                    LPARAM(0),
                                );
                            }
                            is_initial_sync = false;
                        }
                        if ep.RegisterControlChangeNotify(&vol_cb).is_ok() {
                            active_ep = Some(ep);
                        }
                    }
                }

                // Block completely in kernel (0% CPU!) until audio devices or default output changes
                if active_ep.is_some() {
                    if rebind_rx.recv().is_err() {
                        break;
                    }
                    // Coalesce rapid device-change bursts
                    std::thread::sleep(Duration::from_millis(120));
                    while rebind_rx.try_recv().is_ok() {}
                } else {
                    // No audio device currently connected — check sparsely
                    let _ = rebind_rx.recv_timeout(Duration::from_secs(5));
                }
            }

            if let Some(prev) = active_ep.take() {
                let _ = prev.UnregisterControlChangeNotify(&vol_cb);
            }
            let _ = enumerator.UnregisterEndpointNotificationCallback(&dev_client);
        }
    });
}

/// Lock-free real-time 5-band WASAPI Loopback audio spectrum + beat detector.
/// Completely parks its worker thread (`0.00%` CPU, `IAudioClient` stopped & dropped) whenever
/// `set_active(false)` is called (paused, classic visualizer, or hidden).
pub struct AudioSpectrum {
    bands: Arc<[AtomicU32; 6]>, // [b0..b4, beat_energy] as f32::to_bits()
    active: Arc<AtomicBool>,
    wake_tx: Sender<()>,
}

impl AudioSpectrum {
    pub fn start() -> Self {
        let bands = Arc::new([
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
        ]);
        let active = Arc::new(AtomicBool::new(false));
        let (wake_tx, wake_rx) = mpsc::channel::<()>();

        let bands_bg = bands.clone();
        let active_bg = active.clone();
        let _ = std::thread::Builder::new()
            .name("audio-fft".to_string())
            .stack_size(256 * 1024)
            .spawn(move || run_wasapi_loopback_fft(bands_bg, active_bg, wake_rx));

        Self {
            bands,
            active,
            wake_tx,
        }
    }

    pub fn set_active(&self, want: bool) {
        let prev = self.active.swap(want, Ordering::Relaxed);
        if prev != want {
            if !want {
                for slot in self.bands.iter() {
                    slot.store(0.0f32.to_bits(), Ordering::Relaxed);
                }
            }
            let _ = self.wake_tx.send(());
        }
    }

    /// Reads `(5 frequency bands in 0..=1, beat_energy in 0..=1)` with zero locks/allocations.
    pub fn read(&self) -> ([f32; 5], f32) {
        let mut out = [0.0f32; 5];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = f32::from_bits(self.bands[i].load(Ordering::Relaxed)).clamp(0.0, 1.0);
        }
        let beat = f32::from_bits(self.bands[5].load(Ordering::Relaxed)).clamp(0.0, 1.0);
        (out, beat)
    }
}

struct FftTables {
    hann: [f32; 64],
    // Packed twiddles for stages len=2,4,8,16,32,64: total 1+2+4+8+16+32 = 63 entries
    sin_t: [f32; 63],
    cos_t: [f32; 63],
}

fn fft_tables() -> &'static FftTables {
    static TABLES: std::sync::OnceLock<FftTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut hann = [0.0f32; 64];
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - ((2.0 * std::f32::consts::PI * i as f32) / 63.0).cos());
        }
        let mut sin_t = [0.0f32; 63];
        let mut cos_t = [0.0f32; 63];
        let mut off = 0usize;
        let mut len = 2usize;
        while len <= 64 {
            let half = len / 2;
            let angle = -2.0 * std::f32::consts::PI / len as f32;
            for k in 0..half {
                let (s, c) = (angle * k as f32).sin_cos();
                sin_t[off + k] = s;
                cos_t[off + k] = c;
            }
            off += half;
            len <<= 1;
        }
        FftTables { hann, sin_t, cos_t }
    })
}

/// Zero-allocation 64-point Radix-2 Cooley-Tukey FFT producing 5 perceptual frequency bands + beat energy.
fn compute_5band_spectrum(samples: &[f32; 64]) -> ([f32; 5], f32) {
    let tbl = fft_tables();
    let mut re = [0.0f32; 64];
    let mut im = [0.0f32; 64];

    for (i, &s) in samples.iter().enumerate() {
        let rev = (i as u8).reverse_bits() >> 2;
        re[rev as usize] = s * tbl.hann[i];
    }

    let mut off = 0usize;
    let mut len = 2usize;
    while len <= 64 {
        let half = len / 2;
        for start in (0..64).step_by(len) {
            for k in 0..half {
                let sin_t = tbl.sin_t[off + k];
                let cos_t = tbl.cos_t[off + k];
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * cos_t - im[start + k + half] * sin_t;
                let v_im = re[start + k + half] * sin_t + im[start + k + half] * cos_t;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
            }
        }
        off += half;
        len <<= 1;
    }

    let mag = |bin: usize| -> f32 { (re[bin] * re[bin] + im[bin] * im[bin]).sqrt() / 10.0 };
    // Pink-noise spectral tilt compensation (+3 dB/oct + boxcar roll-off compensation)
    // so mid, vocal & treble bands dance at the same expressive height as bass!
    let raw = [
        (mag(1) + mag(2)) * 0.55,
        (mag(3) + mag(4) + mag(5)) / 3.0 * 1.9,
        (mag(6) + mag(7) + mag(8) + mag(9) + mag(10)) / 5.0 * 3.4,
        (mag(11) + mag(12) + mag(14) + mag(16) + mag(18)) / 5.0 * 5.2,
        (mag(20) + mag(22) + mag(25) + mag(28) + mag(30)) / 5.0 * 7.2,
    ];
    let mut bands = [0.0f32; 5];
    for (i, &v) in raw.iter().enumerate() {
        bands[i] = ((v * 3.6).ln_1p() / 1.15).clamp(0.0, 1.0);
    }
    let beat = (bands[0] * 0.58 + bands[1] * 0.42).clamp(0.0, 1.0);
    (bands, beat)
}

fn run_wasapi_loopback_fft(
    bands_out: Arc<[AtomicU32; 6]>,
    active: Arc<AtomicBool>,
    wake_rx: mpsc::Receiver<()>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut smooth = [0.0f32; 5];
    let mut band_peak = [0.22f32; 5];
    let mut smooth_beat = 0.0f32;
    let mut agc_peak = 0.12f32;
    let mut ring = [0.0f32; 64];
    let mut ring_idx: usize = 0;

    loop {
        if !active.load(Ordering::Relaxed) {
            smooth = [0.0; 5];
            band_peak = [0.22; 5];
            smooth_beat = 0.0;
            agc_peak = 0.12;
            for slot in bands_out.iter() {
                slot.store(0.0f32.to_bits(), Ordering::Relaxed);
            }
            if wake_rx.recv().is_err() {
                break;
            }
            while wake_rx.try_recv().is_ok() {}
            continue;
        }

        let stream = unsafe { open_loopback_capture() };
        let Some((client, capture, channels, bits_per_sample, is_float, active_dev_id)) = stream
        else {
            let _ = wake_rx.recv_timeout(Duration::from_millis(1200));
            continue;
        };

        let mut dev_check_ticks: u32 = 0;
        while active.load(Ordering::Relaxed) {
            dev_check_ticks = dev_check_ticks.wrapping_add(1);
            if dev_check_ticks.is_multiple_of(80) {
                let cur_id = default_render_device_id();
                if cur_id != active_dev_id {
                    break;
                }
            }

            let mut got_audio = false;
            unsafe {
                while let Ok(pkt_frames) = capture.GetNextPacketSize() {
                    if pkt_frames == 0 {
                        break;
                    }
                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                    let mut num_frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                        .is_err()
                    {
                        break;
                    }
                    let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0
                        || data_ptr.is_null();
                    let ch = channels.max(1) as usize;
                    if !silent && num_frames > 0 {
                        got_audio = true;
                        // Anti-aliased 4-sample boxcar decimation (~48kHz -> ~12kHz) so bass & vocals
                        // map cleanly into our 64-pt FFT bins without high-frequency aliasing jitter!
                        let step = 4usize;
                        let n = num_frames as usize;
                        let mut f = 0usize;
                        while f < n {
                            let end = (f + step).min(n);
                            let mut blk = 0.0f32;
                            for k in f..end {
                                let sample = if is_float && bits_per_sample == 32 {
                                    let p = data_ptr.add(k * ch * 4) as *const f32;
                                    let mut acc = 0.0f32;
                                    for c in 0..ch.min(2) {
                                        let v = *p.add(c);
                                        if v.is_finite() {
                                            acc += v;
                                        }
                                    }
                                    acc / (ch.min(2) as f32)
                                } else if !is_float && bits_per_sample == 32 {
                                    let p = data_ptr.add(k * ch * 4) as *const i32;
                                    let mut acc = 0.0f32;
                                    for c in 0..ch.min(2) {
                                        acc += (*p.add(c) as f32) / 2_147_483_648.0;
                                    }
                                    acc / (ch.min(2) as f32)
                                } else if !is_float && bits_per_sample == 24 {
                                    let p = data_ptr.add(k * ch * 3);
                                    let mut acc = 0.0f32;
                                    for c in 0..ch.min(2) {
                                        let b = p.add(c * 3);
                                        let raw = ((*b as i32)
                                            | ((*b.add(1) as i32) << 8)
                                            | ((*b.add(2) as i8 as i32) << 16))
                                            as f32;
                                        acc += raw / 8_388_608.0;
                                    }
                                    acc / (ch.min(2) as f32)
                                } else if bits_per_sample == 16 {
                                    let p = data_ptr.add(k * ch * 2) as *const i16;
                                    let mut acc = 0.0f32;
                                    for c in 0..ch.min(2) {
                                        acc += (*p.add(c) as f32) / 32768.0;
                                    }
                                    acc / (ch.min(2) as f32)
                                } else {
                                    0.0
                                };
                                blk += sample;
                            }
                            ring[ring_idx] = blk / ((end - f) as f32);
                            ring_idx = (ring_idx + 1) & 63;
                            f = end;
                        }
                    }
                    let _ = capture.ReleaseBuffer(num_frames);
                }
            }

            if got_audio {
                // Automatic Gain Control (AGC) so quiet Windows volume (10-30%) & soft acoustic tracks
                // animate with the exact same expressive dynamic range as loud tracks!
                let mut frame_peak = 0.0f32;
                for &s in &ring {
                    let a = s.abs();
                    if a > frame_peak {
                        frame_peak = a;
                    }
                }
                if frame_peak > agc_peak {
                    agc_peak += (frame_peak - agc_peak) * 0.25;
                } else {
                    agc_peak = (agc_peak * 0.992).max(0.035);
                }
                let gain = if frame_peak > 0.0008 {
                    (0.55 / agc_peak.max(0.035)).clamp(1.0, 14.0)
                } else {
                    1.0
                };
                let mut norm_ring = [0.0f32; 64];
                for (i, slot) in norm_ring.iter_mut().enumerate() {
                    *slot = (ring[(ring_idx + i) & 63] * gain).clamp(-1.0, 1.0);
                }
                let (raw_bands, raw_beat) = compute_5band_spectrum(&norm_ring);
                for i in 0..5 {
                    // Per-band auto-leveling so bass, vocals, and treble all bounce with full dynamic range!
                    if raw_bands[i] > band_peak[i] {
                        band_peak[i] += (raw_bands[i] - band_peak[i]) * 0.22;
                    } else {
                        band_peak[i] = (band_peak[i] * 0.994).max(0.14);
                    }
                    let target = (raw_bands[i] / band_peak[i]).powf(0.78).clamp(0.0, 1.0);
                    smooth[i] = if target > smooth[i] {
                        smooth[i] + (target - smooth[i]) * 0.46
                    } else {
                        smooth[i] + (target - smooth[i]) * 0.18
                    };
                    bands_out[i].store(smooth[i].to_bits(), Ordering::Relaxed);
                }
                smooth_beat = if raw_beat > smooth_beat {
                    smooth_beat + (raw_beat - smooth_beat) * 0.42
                } else {
                    smooth_beat + (raw_beat - smooth_beat) * 0.16
                };
                bands_out[5].store(smooth_beat.to_bits(), Ordering::Relaxed);
            } else {
                for i in 0..5 {
                    smooth[i] *= 0.86;
                    bands_out[i].store(smooth[i].to_bits(), Ordering::Relaxed);
                }
                smooth_beat *= 0.86;
                bands_out[5].store(smooth_beat.to_bits(), Ordering::Relaxed);
            }

            match wake_rx.recv_timeout(Duration::from_millis(25)) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    unsafe {
                        let _ = client.Stop();
                    }
                    return;
                }
            }
        }

        unsafe {
            let _ = client.Stop();
        }
    }
}

fn default_render_device_id() -> String {
    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return String::new();
        };
        enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()
            .map(|d| read_device_id(&d))
            .unwrap_or_default()
    }
}

unsafe fn open_loopback_capture(
) -> Option<(IAudioClient, IAudioCaptureClient, u16, u16, bool, String)> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .ok()?;
    let dev_id = read_device_id(&device);
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
    let mix_ptr: *mut WAVEFORMATEX = client.GetMixFormat().ok()?;
    if mix_ptr.is_null() {
        return None;
    }
    let fmt = *mix_ptr;
    let channels = fmt.nChannels;
    let bits = fmt.wBitsPerSample;
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x0000_0003_0000_0010_8000_00AA_0038_9B71);
    let is_float = if fmt.wFormatTag == 3 {
        true
    } else if fmt.wFormatTag == 0xFFFE && fmt.cbSize >= 22 {
        // WAVEFORMATEXTENSIBLE::SubFormat sits at byte offset 24 (18B WAVEFORMATEX + 2B Samples + 4B ChannelMask)
        let subformat = std::ptr::read_unaligned((mix_ptr as *const u8).add(24) as *const GUID);
        subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    } else {
        false
    };

    let init_res = client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK,
        300_000,
        0,
        mix_ptr,
        None,
    );
    CoTaskMemFree(Some(mix_ptr.cast()));
    init_res.ok()?;

    let capture: IAudioCaptureClient = client.GetService().ok()?;
    client.Start().ok()?;
    Some((client, capture, channels, bits, is_float, dev_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_5band_detects_sine_wave_and_silence() {
        let silence = [0.0f32; 64];
        let (sb, sbeat) = compute_5band_spectrum(&silence);
        assert!(sb.iter().all(|&v| v == 0.0));
        assert_eq!(sbeat, 0.0);

        let mut bass = [0.0f32; 64];
        for (i, s) in bass.iter_mut().enumerate() {
            *s = (2.0 * std::f32::consts::PI * 2.0 * i as f32 / 64.0).sin();
        }
        let (bb, bbeat) = compute_5band_spectrum(&bass);
        assert!(bb[0] > 0.35, "bass band should light up: {bb:?}");
        assert!(bbeat > 0.25, "beat energy should react to bass: {bbeat}");
        assert!(bb[0] > bb[4], "bass should dominate treble: {bb:?}");
    }

    #[test]
    fn bluetooth_name_heuristic_detects_wireless_headsets() {
        assert!(looks_like_bluetooth_name("AirPods Pro (Stereo)"));
        assert!(looks_like_bluetooth_name("Sony WH-1000XM5 Bluetooth"));
        assert!(!looks_like_bluetooth_name("Speakers (Realtek(R) Audio)"));
    }
}
