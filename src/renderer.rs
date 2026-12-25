use crate::backdrop::CompositionBackdrop;
use crate::ui::BarBlock;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Bitmap, ID2D1Bitmap1, ID2D1BitmapBrush, ID2D1Device, ID2D1DeviceContext,
    ID2D1Factory, ID2D1Factory1, ID2D1Geometry, ID2D1GradientStopCollection, ID2D1LinearGradientBrush,
    ID2D1PathGeometry,
    ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE, D2D1_CREATION_PROPERTIES, D2D1_DEBUG_LEVEL_NONE,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1_THREADING_MODE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Query,
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_QUERY_DESC,
    D3D11_QUERY_EVENT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory5, IDWriteFont, IDWriteFontCollection,
    IDWriteInMemoryFontFileLoader, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIDevice1, IDXGIDevice3, IDXGISwapChain2,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeMedianCut,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

static FONT_INTER: &[u8] = include_bytes!("../fonts/Inter.ttf");
static FONT_JAKARTA: &[u8] = include_bytes!("../fonts/PlusJakartaSans.ttf");

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub fn from_hex(hex: &str, a: f32) -> Self {
        let s = hex.trim().trim_start_matches('#');
        if s.len() == 6 {
            let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(56);
            let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(189);
            let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(248);
            return Self::u8(r, g, b, a);
        }
        Self::u8(56, 189, 248, a)
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a.clamp(0.0, 1.0),
        }
    }

    /// Too dark for a black shadow under it.
    pub fn is_dark(self) -> bool {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b < 0.35
    }

    /// Relative luminance (0..1) as WCAG counts contrast with it.
    fn luminance(self) -> f32 {
        let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast between two colours: 1 = the same, 21 = black on white.
    pub fn contrast(self, other: Rgba) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Paler by `t` (0..1), in the same hue.
    pub fn paler(self, t: f32) -> Rgba {
        let f = |c: f32| c + (1.0 - c) * t;
        Rgba::new(f(self.r), f(self.g), f(self.b), self.a)
    }

    /// The rim `TextEdge::Glow` puts around this colour: the same hue, far darker or far paler.
    fn glow(self) -> Rgba {
        if self.luminance() > 0.18 {
            Rgba::new(self.r * 0.16, self.g * 0.16, self.b * 0.16, self.a)
        } else {
            self.paler(0.86)
        }
    }

    pub fn rgb_key(self) -> u32 {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 16) | (g << 8) | b
    }
}

/// What is drawn around text so it stays readable on whatever is behind it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextEdge {
    None,
    /// A dark copy just below
    Shadow,
    /// A soft rim on every side, in a deep (or pale) shade of the text's own colour
    Glow,
}

/// A font family to choose from.
pub struct FontFamily {
    pub name: String,
    /// Has the accented letters of Vietnamese.
    pub viet: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum FontFamilyKey {
    Segoe,
    Inter,
    Jakarta,
    Custom(String),
}

impl FontFamilyKey {
    fn from_name(family: &str) -> Self {
        let trimmed = family.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("Segoe UI Variable Text") {
            Self::Segoe
        } else if trimmed.eq_ignore_ascii_case("Inter") {
            Self::Inter
        } else if trimmed.eq_ignore_ascii_case("Plus Jakarta Sans") {
            Self::Jakarta
        } else {
            Self::Custom(trimmed.to_string())
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Segoe => "Segoe UI Variable Text",
            Self::Inter => "Inter",
            Self::Jakarta => "Plus Jakarta Sans",
            Self::Custom(s) => s.as_str(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct TextFormatKey {
    family: FontFamilyKey,
    size_tenths: u32,
    weight: u16,
    align: TextAlign,
    wrap: bool,
}

/// GPU-resident decoded album art with pre-built `ID2D1BitmapBrush`es for single-pass
/// rounded-rect drawing (ZERO `PushLayer`/`PopLayer` offscreen render targets!).
pub struct DecodedArt {
    pub art_brush: ID2D1BitmapBrush,
    pub backdrop_brush: Option<ID2D1BitmapBrush>,
    pub backdrop_w: f32,
    pub backdrop_h: f32,
    pub content_rect: D2D_RECT_F,
    pub tint: Rgba,
    /// Mean luminance (0..1) of the image, used to keep white text readable over a bright art tint.
    pub luma: f32,
    /// True when the image is a square icon with transparent corners (e.g. Chrome/Edge fallback logo).
    pub is_placeholder_icon: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CapsuleStopKey {
    preset_id: u8,
    alpha_q: u8,
    spec_q: u8,
    is_studio: bool,
    has_live_blur: bool,
    tint_rgb: u32,
    tone_rgb: u32,
    art_q: u8,
}

/// Cached Direct2D gradient BRUSHES reused across 240Hz frames (ZERO per-frame COM allocs!).
/// Each frame only mutates brush start/end/center/radius in-place.
struct CapsuleBrushCache {
    key: CapsuleStopKey,
    base: Option<ID2D1LinearGradientBrush>,
    scrim: Option<ID2D1LinearGradientBrush>,
    sheen: Option<ID2D1RadialGradientBrush>,
    caustic: Option<ID2D1RadialGradientBrush>,
    cap_fresnel: Option<ID2D1RadialGradientBrush>,
    inner_bevel: Option<ID2D1LinearGradientBrush>,
    rim: Option<ID2D1LinearGradientBrush>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlassBtnKey {
    is_circle: bool,
    hovered: bool,
    active: bool,
    primary: bool,
    accent_rgb: u32,
}

struct GlassPanelCache {
    tint_rgb: u32,
    spec_q: u8,
    body: Option<ID2D1LinearGradientBrush>,
    sheen: Option<ID2D1RadialGradientBrush>,
    caustic: Option<ID2D1RadialGradientBrush>,
    bevel: Option<ID2D1LinearGradientBrush>,
    rim: Option<ID2D1LinearGradientBrush>,
}

pub struct NativeRenderer {
    _d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    dxgi_device3: Option<IDXGIDevice3>,
    _d2d_device: ID2D1Device,
    d2d_factory: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    backdrop: Option<CompositionBackdrop>,
    dcomp_fallback: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    ink: Rgba,
    tone: Option<Rgba>,
    art_strength: f32,
    /// What is drawn around text (the "Text shadow" setting).
    pub text_edge: TextEdge,
    /// While an icon's glow is drawn: every solid colour becomes this one, its alpha times the other.
    glow_pass: std::cell::Cell<Option<(Rgba, f32)>>,
    /// Hue strips by the saturation (%) they show, and the two veils of `draw_shade_plane`.
    hue_brushes: HashMap<u8, ID2D1LinearGradientBrush>,
    /// `push_side_fade`: the faded part of the width, and its mask
    side_fade: Option<(f32, ID2D1LinearGradientBrush)>,
    shade_brushes: Option<(ID2D1LinearGradientBrush, ID2D1LinearGradientBrush)>,
    dwrite: IDWriteFactory,
    fonts_loaded: bool,
    _font_loader: Option<IDWriteInMemoryFontFileLoader>,
    custom_fonts: Option<IDWriteFontCollection>,
    wic: Option<IWICImagingFactory>,
    brush: ID2D1SolidColorBrush,
    round_stroke: Option<windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle>,
    capsule_brushes: Option<CapsuleBrushCache>,
    glass_panel_brushes: Option<GlassPanelCache>,
    btn_brushes: HashMap<GlassBtnKey, (ID2D1LinearGradientBrush, ID2D1LinearGradientBrush)>,
    format_cache: HashMap<TextFormatKey, IDWriteTextFormat>,
    width_cache: HashMap<u64, f32>,
    /// `fill_rounded_rect_cut` shapes already cut, by what they were cut from.
    cut_cache: std::cell::RefCell<HashMap<u64, ID2D1Geometry>>,
    /// Tracks previous two frames' dirty rects (BufferCount: 2 flip-sequential) for clipped Clear & Present1.
    prev_dirty_rect: Option<RECT>,
    prev2_dirty_rect: Option<RECT>,
    full_present_countdown: u8,
    /// Vertical blanks each frame stays on screen (`set_present_interval`).
    present_interval: u32,
    /// How long the display may go on showing the frame before the last one.
    panel_hold: std::time::Duration,
    /// Top Bar mode: full-width glass bar drawn behind the Island + horizontal Island shift (DIPs).
    bar: Option<BarSpec>,
    /// The split looks' glass blocks (canvas DIPs), drawn in place of the one bubble.
    bar_blocks: [Option<BarBlock>; 3],
    /// Soft blocks' shape and edge line, as last built (window DIPs).
    soft_paths: Vec<(BarBlock, ID2D1PathGeometry, ID2D1PathGeometry)>,
    bar_brushes: Option<CapsuleBrushCache>,
    island_dx: f32,
    /// Region cleared by the current frame's `begin_frame` (`None` = whole surface).
    frame_clip: Option<D2D_RECT_F>,
    /// Left and right (Island DIPs) of what `push_bar_clip` lets through, while it is on.
    bar_span: Option<(f32, f32)>,
    /// Identity of the album art / tint last painted into the bar (repaint whole bar on change).
    bar_art_key: (usize, u32, u32),
    pub device_lost: bool,
    pub phys_w: u32,
    pub phys_h: u32,
    pub dpi: f32,
    presenter: Presenter,
    /// The swap chain's frame latency waitable object (`frame_slot`).
    frame_wait: Option<HANDLE>,
    /// The display has taken the last frame: the next may be drawn (since when it has waited).
    frame_slot: bool,
    slot_wait_since: Option<std::time::Instant>,
    /// Blur behind the glass: asked for by the frame being drawn, of the newest frame the GPU
    /// finished (and when), of the one before it, and of those it is still drawing (`pump_panel`).
    blur_want: BlurPlaces,
    blur_shown: BlurPlaces,
    blur_before: Option<(BlurPlaces, std::time::Instant)>,
    blur_queue: std::collections::VecDeque<(BlurPlaces, Option<ID3D11Query>)>,
    /// Finished queries, used again.
    panel_queries: Vec<ID3D11Query>,
}

/// Where the popup blur panel goes: (x, y, w, h, radius) in Island canvas DIPs, and its opacity.
pub type PanelPlace = Option<((f32, f32, f32, f32, f32), f32)>;
/// Everything blurred behind one frame.
#[derive(Clone, Copy, Default, PartialEq)]
struct BlurPlaces {
    /// The open popup's panel, and the notification card's.
    panels: [PanelPlace; 2],
    /// The bar's glass blocks (window DIPs).
    bar: [Option<BarBlock>; 3],
}

/// The part of the popup blur panel inside both places.
fn panel_inside_both(a: PanelPlace, b: PanelPlace) -> PanelPlace {
    let ((ax, ay, aw, ah, ar), ao) = a?;
    let ((bx, by, bw, bh, br), bo) = b?;
    let (x, y) = (ax.max(bx), ay.max(by));
    let (w, h) = ((ax + aw).min(bx + bw) - x, (ay + ah).min(by + bh) - y);
    (w > 0.0 && h > 0.0).then(|| ((x, y, w, h, ar.max(br)), ao.min(bo)))
}

/// A frame handed to the present thread: the dirty rect (`None` = whole surface) and vsync.
struct PresentJob {
    dirty: Option<RECT>,
    sync: u32,
}

struct PresentState {
    job: Option<PresentJob>,
    /// A frame is queued or being presented: the back buffer isn't ours to draw into yet.
    busy: bool,
    quit: bool,
}

struct PresentShared {
    state: std::sync::Mutex<PresentState>,
    cv: std::sync::Condvar,
    lost: std::sync::atomic::AtomicBool,
}

struct SendSwapChain(IDXGISwapChain1);
// SAFETY: the swap chain is only presented on the present thread, and only while the UI thread
// leaves the device alone (it waits for `busy` to clear); the D3D device is multithread-protected.
unsafe impl Send for SendSwapChain {}

/// Presents frames on its own thread. `Present` can block for a long time when the GPU is
/// swamped (half a second while Windows switches the Bluetooth radio): there it held up the UI
/// thread, so clicks and hovers froze. Now the UI thread keeps handling input and simply draws
/// the next frame once the previous one is out.
struct Presenter {
    shared: std::sync::Arc<PresentShared>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Presents inline if the thread couldn't be started.
    swap_chain: IDXGISwapChain1,
}

impl Presenter {
    fn new(swap_chain: &IDXGISwapChain1, hwnd: HWND) -> Self {
        let shared = std::sync::Arc::new(PresentShared {
            state: std::sync::Mutex::new(PresentState {
                job: None,
                busy: false,
                quit: false,
            }),
            cv: std::sync::Condvar::new(),
            lost: std::sync::atomic::AtomicBool::new(false),
        });
        let sh = shared.clone();
        let sc = SendSwapChain(swap_chain.clone());
        let hwnd_raw = hwnd.0 as isize;
        let thread = std::thread::Builder::new()
            .name("present".to_string())
            .stack_size(256 * 1024)
            .spawn(move || Self::run(sh, sc, hwnd_raw))
            .ok();
        Self {
            shared,
            thread,
            swap_chain: swap_chain.clone(),
        }
    }

    fn is_lost(code: i32) -> bool {
        const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;
        const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
        const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
        matches!(
            code,
            D2DERR_RECREATE_TARGET | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET
        )
    }

    /// Presents `job`; true if the device is gone.
    fn present(sc: &IDXGISwapChain1, job: PresentJob) -> bool {
        let hr = unsafe {
            match job.dirty {
                Some(mut d) => {
                    let params = DXGI_PRESENT_PARAMETERS {
                        DirtyRectsCount: 1,
                        pDirtyRects: &mut d,
                        pScrollRect: std::ptr::null_mut(),
                        pScrollOffset: std::ptr::null_mut(),
                    };
                    let hr1 = sc.Present1(job.sync, Default::default(), &params);
                    if hr1.is_err() && !Self::is_lost(hr1.0) {
                        sc.Present(job.sync, Default::default())
                    } else {
                        hr1
                    }
                }
                None => sc.Present(job.sync, Default::default()),
            }
        };
        Self::is_lost(hr.0)
    }

    fn run(sh: std::sync::Arc<PresentShared>, sc: SendSwapChain, hwnd_raw: isize) {
        loop {
            let job = {
                let Ok(mut st) = sh.state.lock() else { return };
                loop {
                    if st.quit {
                        return;
                    }
                    if let Some(j) = st.job.take() {
                        break j;
                    }
                    st = match sh.cv.wait(st) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
            };
            if Self::present(&sc.0, job) {
                sh.lost.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let Ok(mut st) = sh.state.lock() {
                st.busy = false;
            }
            sh.cv.notify_all();
            // Wake the UI thread: it may be waiting to draw the next frame.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    windows::Win32::UI::WindowsAndMessaging::WM_NULL,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }

    fn busy(&self) -> bool {
        self.shared.state.lock().map(|s| s.busy).unwrap_or(false)
    }

    fn submit(&self, job: PresentJob) {
        if self.thread.is_none() {
            if Self::present(&self.swap_chain, job) {
                self.shared.lost.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        }
        if let Ok(mut st) = self.shared.state.lock() {
            st.job = Some(job);
            st.busy = true;
        }
        self.shared.cv.notify_all();
    }

    /// Blocks until the last frame is out (before resizing / trimming the device).
    fn wait_idle(&self) {
        let Ok(mut st) = self.shared.state.lock() else { return };
        while st.busy && !st.quit {
            st = match self.shared.cv.wait(st) {
                Ok(g) => g,
                Err(_) => return,
            };
        }
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        if let Ok(mut st) = self.shared.state.lock() {
            st.quit = true;
        }
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Static full-width bar bubble (Top Bar mode), in canvas DIPs. Drawn with the exact same
/// liquid-glass capsule + real-time backdrop blur as the Island itself.
#[derive(Clone, Debug, PartialEq)]
pub struct BarSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    /// Shift applied to all Island drawing so the (unchanged) Island UI sits centered.
    pub island_dx: f32,
    pub preset: String,
    pub glass_alpha: f32,
    pub specular: f32,
    pub shadow: f32,
}

/// Presets over the strongly blurred backdrop (the coloured ones are tinted Smoked glass).
fn preset_blurs(preset: &str) -> bool {
    !matches!(preset, "liquid" | "crystal")
}

fn translation(dx: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: dx,
        M32: 0.0,
    }
}

impl Drop for NativeRenderer {
    fn drop(&mut self) {
        self.presenter.wait_idle();
        if let Some(h) = self.frame_wait.take() {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        if let Some(loader) = self._font_loader.take() {
            unsafe {
                if let Ok(factory5) = self.dwrite.cast::<IDWriteFactory5>() {
                    let _ = factory5.UnregisterFontFileLoader(&loader);
                }
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Encodes `text` into a stack buffer for short strings (0 heap allocs!) or falls back to `Vec<u16>`.
fn with_utf16<R>(text: &str, f: impl FnOnce(&[u16]) -> R) -> R {
    if text.len() <= 128 {
        let mut stack = [0u16; 128];
        let mut n = 0usize;
        for u in text.encode_utf16() {
            if n < stack.len() {
                stack[n] = u;
                n += 1;
            } else {
                let heap: Vec<u16> = text.encode_utf16().collect();
                return f(&heap);
            }
        }
        f(&stack[..n])
    } else {
        let heap: Vec<u16> = text.encode_utf16().collect();
        f(&heap)
    }
}

fn union_rect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

impl NativeRenderer {
    pub fn new(hwnd: HWND, phys_w: u32, phys_h: u32, dpi: f32) -> Result<Self, String> {
        unsafe {
            let mut d3d_device = None;
            let mut d3d_context = None;
            let mut create = |driver| {
                D3D11CreateDevice(
                    None,
                    driver,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_context),
                )
            };
            // No usable GPU driver (virtual machine, driver being installed): draw on the CPU.
            create(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| create(D3D_DRIVER_TYPE_WARP))
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
            let d3d_device = d3d_device.ok_or("No D3D11 device")?;
            let d3d_context = d3d_context.ok_or("No D3D11 immediate context")?;
            // Frames are presented on their own thread (`Presenter`).
            if let Ok(mt) = d3d_context.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            // One frame in flight: a frame shows as soon as the display can take it (no queue of
            // stale frames), and drawing paces itself to the display.
            if let Ok(d1) = d3d_device.cast::<IDXGIDevice1>() {
                let _ = d1.SetMaximumFrameLatency(1);
            }
            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("Cast IDXGIDevice failed: {e}"))?;
            // These frames are tiny but each has a deadline: ahead of other apps' work, or a popup
            // opens in jerks while a browser keeps the GPU full (video, page previews).
            let _ = dxgi_device.SetGPUThreadPriority(7);
            let dxgi_device3: Option<IDXGIDevice3> = d3d_device.cast().ok();

            let d2d_device = D2D1CreateDevice(
                &dxgi_device,
                Some(&D2D1_CREATION_PROPERTIES {
                    threadingMode: D2D1_THREADING_MODE_SINGLE_THREADED,
                    debugLevel: D2D1_DEBUG_LEVEL_NONE,
                    options: D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                }),
            )
            .map_err(|e| format!("D2D1CreateDevice failed: {e}"))?;

            let d2d_factory: ID2D1Factory1 = d2d_device
                .GetFactory()
                .map_err(|e| format!("GetFactory failed: {e}"))?
                .cast()
                .map_err(|e| format!("Cast ID2D1Factory1 failed: {e}"))?;

            let dc = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext failed: {e}"))?;
            dc.SetDpi(dpi, dpi);

            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))
                .map_err(|e| format!("CreateDXGIFactory2 failed: {e}"))?;

            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: phys_w.max(64),
                Height: phys_h.max(64),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            };

            let swap_chain = dxgi_factory
                .CreateSwapChainForComposition(&d3d_device, &sc_desc, None)
                .map_err(|e| format!("CreateSwapChainForComposition failed: {e}"))?;
            // Signalled each time the display has taken the last frame: the next one is drawn
            // then, so frames follow the display's refreshes.
            let frame_wait = swap_chain.cast::<IDXGISwapChain2>().ok().and_then(|sc2| {
                let _ = sc2.SetMaximumFrameLatency(1);
                let h = sc2.GetFrameLatencyWaitableObject();
                (!h.is_invalid()).then_some(h)
            });

            // Prefer Windows.UI.Composition for REAL-TIME 240Hz GPU Gaussian-blurred rounded backdrop!
            // Fall back cleanly to classic IDCompositionDevice if unavailable on legacy Windows builds.
            let (backdrop, dcomp_fallback) =
                match CompositionBackdrop::new(hwnd, &swap_chain, phys_w, phys_h) {
                    Ok(b) => (Some(b), None),
                    Err(_) => {
                        let dcomp_device: IDCompositionDevice =
                            DCompositionCreateDevice(&dxgi_device)
                                .map_err(|e| format!("DCompositionCreateDevice failed: {e}"))?;
                        let dcomp_target = dcomp_device
                            .CreateTargetForHwnd(hwnd, true)
                            .map_err(|e| format!("CreateTargetForHwnd failed: {e}"))?;
                        let dcomp_visual = dcomp_device
                            .CreateVisual()
                            .map_err(|e| format!("CreateVisual failed: {e}"))?;
                        dcomp_visual
                            .SetContent(&swap_chain)
                            .map_err(|e| format!("SetContent failed: {e}"))?;
                        dcomp_target
                            .SetRoot(&dcomp_visual)
                            .map_err(|e| format!("SetRoot failed: {e}"))?;
                        dcomp_device
                            .Commit()
                            .map_err(|e| format!("DComp Commit failed: {e}"))?;
                        (None, Some((dcomp_device, dcomp_target, dcomp_visual)))
                    }
                };

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let brush = dc
                .CreateSolidColorBrush(&Rgba::new(1.0, 1.0, 1.0, 1.0).to_d2d(), None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;

            let round_stroke = ID2D1Factory::CreateStrokeStyle(
                &d2d_factory,
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )
            .ok();

            let presenter = Presenter::new(&swap_chain, hwnd);
            let mut renderer = Self {
                _d3d_device: d3d_device,
                d3d_context,
                dxgi_device3,
                _d2d_device: d2d_device,
                d2d_factory,
                dc,
                swap_chain,
                backdrop,
                dcomp_fallback,
                dwrite,
                fonts_loaded: false,
                _font_loader: None,
                custom_fonts: None,
                wic: None,
                brush,
                round_stroke,
                capsule_brushes: None,
                glass_panel_brushes: None,
                btn_brushes: HashMap::with_capacity(16),
                format_cache: HashMap::with_capacity(24),
                width_cache: HashMap::with_capacity(64),
                cut_cache: Default::default(),
                prev_dirty_rect: None,
                prev2_dirty_rect: None,
                full_present_countdown: 2,
                present_interval: 1,
                panel_hold: std::time::Duration::from_millis(16),
                bar: None,
                bar_blocks: [None; 3],
                soft_paths: Vec::new(),
                bar_brushes: None,
                island_dx: 0.0,
                ink: Rgba::new(1.0, 1.0, 1.0, 1.0),
                tone: None,
                art_strength: 1.0,
                text_edge: TextEdge::Shadow,
                glow_pass: std::cell::Cell::new(None),
                hue_brushes: HashMap::new(),
                side_fade: None,
                shade_brushes: None,
                frame_clip: None,
                bar_span: None,
                bar_art_key: (0, 0, 0),
                device_lost: false,
                phys_w,
                phys_h,
                dpi,
                presenter,
                frame_wait,
                frame_slot: false,
                slot_wait_since: None,
                blur_want: BlurPlaces::default(),
                blur_shown: BlurPlaces::default(),
                blur_before: None,
                blur_queue: std::collections::VecDeque::new(),
                panel_queries: Vec::new(),
            };
            renderer.bind_swapchain_target()?;
            Ok(renderer)
        }
    }

    fn bind_swapchain_target(&mut self) -> Result<(), String> {
        unsafe {
            let surface: IDXGISurface = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain GetBuffer failed: {e}"))?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target: ID2D1Bitmap1 = self
                .dc
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?;
            self.dc.SetTarget(&target);
            self.dc.SetDpi(self.dpi, self.dpi);
            Ok(())
        }
    }

    pub fn resize(&mut self, phys_w: u32, phys_h: u32, dpi: f32) {
        let w = phys_w.max(64);
        let h = phys_h.max(64);
        if w == self.phys_w && h == self.phys_h && (dpi - self.dpi).abs() < 0.1 {
            return;
        }
        self.presenter.wait_idle();
        self.phys_w = w;
        self.phys_h = h;
        self.dpi = dpi;
        self.prev_dirty_rect = None;
        self.prev2_dirty_rect = None;
        self.width_cache.clear();
        self.full_present_countdown = 2;
        unsafe {
            self.dc.SetTarget(None);
            if self
                .swap_chain
                .ResizeBuffers(
                    2,
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
                )
                .is_ok()
            {
                let _ = self.bind_swapchain_target();
                if let Some(ref b) = self.backdrop {
                    b.resize_surface(w, h);
                }
                if let Some((ref dcomp, _, _)) = self.dcomp_fallback {
                    let _ = dcomp.Commit();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_backdrop(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        preset: &str,
        opacity: f32,
    ) {
        let scale = (self.dpi / 96.0).max(1.0);
        let dx = self.island_dx;
        if let Some(ref mut b) = self.backdrop {
            let frosted = preset_blurs(preset);
            b.set_frosted_mode(frosted);
            b.update_capsule(x + dx, y, w, h, r, scale, opacity);
        }
    }

    /// Enables/updates/disables the Top Bar bubble. Any change forces a full repaint.
    pub fn set_bar(&mut self, bar: Option<BarSpec>) {
        if self.bar != bar {
            self.bar = bar;
            self.full_present_countdown = 2;
            self.prev_dirty_rect = None;
            self.prev2_dirty_rect = None;
        }
    }

    /// The split looks' glass blocks (canvas DIPs), or none for the one long bubble.
    pub fn set_bar_blocks(&mut self, blocks: [Option<BarBlock>; 3]) {
        self.bar_blocks = blocks;
    }

    /// Draws the Top Bar bubble (clipped to the region cleared this frame) with the same album-art
    /// ambient tint as the Island, then switches the device context into the shifted Island space.
    /// Must be called right after `begin_frame`, before any Island drawing.
    pub fn draw_bar(&mut self, ambient_art: Option<&DecodedArt>, ambient_opacity: f32) {
        let mut clip = self.frame_clip;
        if self.bar.is_some() {
            let art_key = (
                ambient_art.map_or(0, |a| a as *const DecodedArt as usize),
                ambient_art.map_or(0, |a| a.tint.rgb_key()),
                ambient_opacity.to_bits(),
            );
            if art_key != self.bar_art_key {
                // New song / tint: repaint the whole bar (nothing else is drawn yet this frame).
                self.bar_art_key = art_key;
                if clip.is_some() {
                    unsafe {
                        self.dc.Clear(Some(&D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }));
                    }
                    clip = None;
                }
                self.full_present_countdown = 2;
            }
        }
        let Some(b) = self.bar.clone() else {
            self.island_dx = 0.0;
            self.blur_want.bar = [None; 3];
            return;
        };
        let blocks = if self.bar_blocks == [None; 3] {
            let one = BarBlock { x: b.x, y: b.y, w: b.w, h: b.h, r: b.r, ..BarBlock::default() };
            [Some(one), None, None]
        } else {
            self.bar_blocks.map(|k| k.map(|k| k.placed(b.island_dx, 1.0)))
        };
        if let Some(ref mut bd) = self.backdrop {
            bd.set_frosted_mode(preset_blurs(&b.preset));
        }
        self.blur_want.bar = blocks;
        unsafe {
            if let Some(c) = clip {
                self.dc.PushAxisAlignedClip(
                    &c,
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
        }
        // Separate brush cache so bar & Island (different opacities) never thrash each other.
        std::mem::swap(&mut self.capsule_brushes, &mut self.bar_brushes);
        for k in blocks.iter().flatten() {
            let (x, y, w, h) = k.rounded();
            let soft = if k.soft { self.soft_path_of(k) } else { None };
            let shape = soft.as_ref().map(|(fill, edge)| (fill, edge));
            self.draw_glass(
                (x, y, w, h, k.r),
                shape,
                &b.preset,
                b.glass_alpha,
                b.specular,
                b.shadow,
                false,
                ambient_art,
                ambient_opacity,
            );
        }
        std::mem::swap(&mut self.capsule_brushes, &mut self.bar_brushes);
        unsafe {
            if clip.is_some() {
                self.dc.PopAxisAlignedClip();
            }
            self.island_dx = b.island_dx;
            self.dc.SetTransform(&translation(b.island_dx));
        }
    }

    /// A soft block's shape and edge line (window DIPs), built once while it keeps its place.
    fn soft_path_of(&mut self, k: &BarBlock) -> Option<(ID2D1Geometry, ID2D1Geometry)> {
        let cached = self.soft_paths.iter().find(|(b, _, _)| b == k);
        let (fill, edge) = match cached {
            Some((_, f, e)) => (f.clone(), e.clone()),
            None => {
                let factory: ID2D1Factory = self.d2d_factory.cast().ok()?;
                let fill = crate::barshape::soft_path(&factory, k, false).ok()?;
                let edge = crate::barshape::soft_path(&factory, k, true).ok()?;
                // The blocks of one frame at most (they move every frame while they slide).
                self.soft_paths.truncate(2);
                self.soft_paths.insert(0, (*k, fill.clone(), edge.clone()));
                (fill, edge)
            }
        };
        Some((fill.cast().ok()?, edge.cast().ok()?))
    }

    /// Clips drawing to the region cleared this frame (window DIPs), so overlays outside the
    /// Island never stack on stale pixels. Returns `false` (nothing pushed) for a full clear.
    pub fn push_frame_clip(&mut self) -> bool {
        let Some(c) = self.frame_clip else {
            return false;
        };
        unsafe {
            self.dc.SetTransform(&translation(0.0));
            self.dc.PushAxisAlignedClip(
                &c,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
            );
            self.dc.SetTransform(&translation(self.island_dx));
        }
        true
    }

    /// Blur panels (popup, notification card) for the frame being drawn. Windows moves a panel at
    /// once but shows the frame only when the GPU has drawn it, so the panels wait for that
    /// (`pump_panel`): moved right away they ran ahead of the glass.
    pub fn sync_panel_backdrop(&mut self, panels: [PanelPlace; 2]) {
        self.blur_want.panels = panels.map(|p| p.filter(|&(_, op)| op > 0.005));
    }

    /// Notes where this frame wants its blur, if that changed. Call after the frame's drawing.
    fn queue_panel(&mut self) {
        let last = self.blur_queue.back().map_or(self.blur_shown, |f| f.0);
        if self.blur_want == last {
            return;
        }
        let query = self.panel_queries.pop().or_else(|| {
            let desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut q = None;
            unsafe { self._d3d_device.CreateQuery(&desc, Some(&mut q)).ok()? };
            q
        });
        if let Some(ref q) = query {
            unsafe { self.d3d_context.End(q) };
        }
        self.blur_queue.push_back((self.blur_want, query));
    }

    /// Moves the blur to the newest frame the GPU has finished. The display may still
    /// show the one before for a frame, so until then it stays inside both: blur outside the glass
    /// is seen, a frame's worth missing at the edge is not. True while there is more to come: call
    /// again in a moment.
    pub fn pump_panel(&mut self) -> bool {
        if self.blur_queue.is_empty() && self.blur_before.is_none() {
            return false;
        }
        // The present thread holds the device while it presents.
        if self.presenter.busy() {
            return true;
        }
        while let Some((_, query)) = self.blur_queue.front() {
            let done = query.as_ref().is_none_or(|q| {
                let mut done = BOOL(0);
                let got = unsafe {
                    self.d3d_context.GetData(
                        q,
                        Some((&mut done as *mut BOOL).cast()),
                        std::mem::size_of::<BOOL>() as u32,
                        D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                    )
                };
                got.is_err() || done.as_bool()
            });
            if !done {
                break;
            }
            if let Some((place, query)) = self.blur_queue.pop_front() {
                let before = std::mem::replace(&mut self.blur_shown, place);
                self.blur_before = Some((before, std::time::Instant::now()));
                self.panel_queries.extend(query);
            }
        }
        if self.blur_before.is_some_and(|(_, at)| at.elapsed() >= self.panel_hold) {
            self.blur_before = None;
        }
        let scale = (self.dpi / 96.0).max(1.0);
        let dx = self.island_dx;
        if let Some(ref mut b) = self.backdrop {
            let before = self.blur_before.map(|(before, _)| before);
            let bar: Vec<BarBlock> = (0..3)
                .filter_map(|i| {
                    let shown = self.blur_shown.bar[i]?;
                    let block = before.and_then(|b| b.bar[i]).map_or(shown, |b| shown.inside_both(&b));
                    Some(block.placed(0.0, scale))
                })
                .collect();
            b.update_bar(&bar);
            for (i, &shown) in self.blur_shown.panels.iter().enumerate() {
                let place = match before {
                    Some(before) => panel_inside_both(before.panels[i], shown),
                    None => shown,
                };
                b.update_panel(
                    i,
                    place.map(|((x, y, w, h, r), _)| (x + dx, y, w, h, r)),
                    scale,
                    place.map_or(0.0, |(_, op)| op),
                );
            }
        }
        !self.blur_queue.is_empty() || self.blur_before.is_some()
    }

    /// Top Bar: clips drawing to the bar bubble ∩ the region cleared this frame (so widgets drawn
    /// inside the bar never stack on stale pixels). Returns `false` (nothing pushed) without a bar.
    pub fn push_bar_clip(&mut self) -> bool {
        let Some(ref b) = self.bar else {
            return false;
        };
        let mut c = D2D_RECT_F {
            left: b.x,
            top: b.y,
            right: b.x + b.w,
            bottom: b.y + b.h,
        };
        if let Some(f) = self.frame_clip {
            c.left = c.left.max(f.left);
            c.top = c.top.max(f.top);
            c.right = c.right.min(f.right).max(c.left);
            c.bottom = c.bottom.min(f.bottom).max(c.top);
        }
        self.bar_span = Some((c.left - self.island_dx, c.right - self.island_dx));
        unsafe {
            // The clip is given in window DIPs (before the Island shift).
            self.dc.SetTransform(&translation(0.0));
            self.dc.PushAxisAlignedClip(
                &c,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
            );
            self.dc.SetTransform(&translation(self.island_dx));
        }
        true
    }

    pub fn pop_bar_clip(&mut self) {
        self.bar_span = None;
        self.pop_rect_clip();
    }

    /// Top Bar: a small pill inside the bar, drawn with the bar's own liquid-glass settings
    /// (preset, opacity, specular, shadow) and album-art tint. Island canvas DIPs.
    pub fn draw_bar_block(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ambient_art: Option<&DecodedArt>,
        ambient_opacity: f32,
    ) {
        if beside(self.bar_span, x, w) {
            return;
        }
        let Some(b) = self.bar.clone() else {
            return;
        };
        std::mem::swap(&mut self.capsule_brushes, &mut self.bar_brushes);
        self.draw_liquid_capsule(
            x,
            y,
            w,
            h,
            h * 0.5,
            &b.preset,
            b.glass_alpha,
            b.specular,
            // Softer than the bar's own shadow so it stays inside the bar bubble.
            b.shadow * 0.6,
            false,
            ambient_art,
            ambient_opacity,
        );
        std::mem::swap(&mut self.capsule_brushes, &mut self.bar_brushes);
    }

    /// Lightweight stall-free cleanup safe to call while music/lyrics are playing
    /// (drops transient WIC decoder without evicting active DirectWrite fonts, GPU brushes, or VRAM!).
    pub fn trim_transient_caches(&mut self) {
        self.wic = None;
        if self.btn_brushes.is_empty() {
            self.btn_brushes.shrink_to_fit();
        }
    }

    /// Releases Direct2D/WIC caches, clears D3D11 immediate context bindings, and calls IDXGIDevice3::Trim()
    /// to reclaim GPU staging buffers & driver working-set RAM when genuinely idle/paused.
    /// The previous frame is still on its way to the screen: don't draw yet (the present thread
    /// wakes the window when it's done). Also picks up a device loss it ran into.
    pub fn present_busy(&mut self) -> bool {
        if self.presenter.shared.lost.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.device_lost = true;
        }
        self.presenter.busy()
    }

    pub fn trim_gpu_memory(&mut self) {
        self.presenter.wait_idle();
        self.format_cache.clear();
        self.format_cache.shrink_to_fit();
        self.width_cache.clear();
        self.width_cache.shrink_to_fit();
        self.btn_brushes.clear();
        self.btn_brushes.shrink_to_fit();
        self.capsule_brushes = None;
        self.bar_brushes = None;
        self.glass_panel_brushes = None;
        self.wic = None;
        unsafe {
            self.d3d_context.ClearState();
            if let Some(ref dxgi3) = self.dxgi_device3 {
                dxgi3.Trim();
            }
        }
    }

    fn ensure_embedded_fonts(&mut self) {
        if !self.fonts_loaded {
            self.fonts_loaded = true;
            let (loader, col) = load_embedded_fonts(&self.dwrite);
            self._font_loader = loader;
            self.custom_fonts = col;
        }
    }

    /// Colour of every white text and icon, the user's choice (set before each frame).
    pub fn set_ink(&mut self, c: Rgba) {
        self.ink = c;
    }

    /// Glass colour of a coloured preset (`None` = the plain one's tint) and how strongly the album
    /// art colours the glass (1.0 = normal), set before each frame. A change repaints everything
    /// once; the glass brushes are only rebuilt then.
    pub fn set_tone(&mut self, tone: Option<Rgba>, art_strength: f32) {
        if self.tone != tone || self.art_strength != art_strength {
            self.tone = tone;
            self.art_strength = art_strength;
            self.full_present_countdown = 2;
            self.prev_dirty_rect = None;
            self.prev2_dirty_rect = None;
        }
    }

    /// `c` in the user's text colour when it is white (its opacity stays); other colours (accent,
    /// warnings, battery) are left alone.
    pub fn ink(&self, c: Rgba) -> Rgba {
        if c.r >= 0.98 && c.g >= 0.98 && c.b >= 0.98 {
            self.ink.with_alpha(c.a)
        } else {
            c
        }
    }

    /// Starts a frame that redraws what the last two changed, plus `also` (DIPs as drawn then).
    pub fn begin_frame(&mut self, sharpness: &str, also: Option<crate::ui::RectF>) {
        self.text_edge = match sharpness {
            "smooth" => TextEdge::None,
            "glow" => TextEdge::Glow,
            _ => TextEdge::Shadow,
        };
        self.frame_clip = self.begin_frame_clear(also);
        self.island_dx = 0.0;
    }

    /// Clears the frame; returns the clip that was cleared (`None` = whole surface).
    fn begin_frame_clear(&self, also: Option<crate::ui::RectF>) -> Option<D2D_RECT_F> {
        unsafe {
            self.dc.BeginDraw();
            self.dc.SetTransform(&translation(0.0));
            self.dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let clear_col = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            if self.full_present_countdown == 0 {
                if let (Some(p1), Some(p2)) = (self.prev_dirty_rect, self.prev2_dirty_rect) {
                    let mut u = union_rect(p1, p2);
                    if let Some(a) = also {
                        u = union_rect(u, self.dirty_px(a.x, a.y, a.w, a.h));
                    }
                    let inv_scale = 96.0 / self.dpi.max(72.0);
                    let clip = D2D_RECT_F {
                        left: (u.left as f32 * inv_scale - 2.0).max(0.0),
                        top: (u.top as f32 * inv_scale - 2.0).max(0.0),
                        right: (u.right as f32 * inv_scale + 2.0),
                        bottom: (u.bottom as f32 * inv_scale + 2.0),
                    };
                    self.dc.PushAxisAlignedClip(
                        &clip,
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                    self.dc.Clear(Some(&clear_col));
                    self.dc.PopAxisAlignedClip();
                    return Some(clip);
                }
            }
            self.dc.Clear(Some(&clear_col));
            None
        }
    }

    /// The pixels a repainted area covers, with the margin its shadow needs.
    fn dirty_px(&self, dip_x: f32, dip_y: f32, dip_w: f32, dip_h: f32) -> RECT {
        let scale = (self.dpi / 96.0).max(1.0);
        let dip_x = dip_x + self.island_dx;
        let pad_l = 14.0;
        let pad_t = 10.0;
        let pad_r = 14.0;
        let pad_b = 20.0;

        RECT {
            left: (((dip_x - pad_l) * scale).floor() as i32).clamp(0, self.phys_w as i32),
            top: (((dip_y - pad_t) * scale).floor() as i32).clamp(0, self.phys_h as i32),
            right: (((dip_x + dip_w + pad_r) * scale).ceil() as i32).clamp(0, self.phys_w as i32),
            bottom: (((dip_y + dip_h + pad_b) * scale).ceil() as i32).clamp(0, self.phys_h as i32),
        }
    }

    /// Presents the frame using DXGI `Present1` with a tight dirty rectangle covering only the
    /// capsule + shadow (+ previous frame's bounds), cutting DWM composition bandwidth by ~90% when collapsed!
    pub fn end_frame_dirty(&mut self, vsync: bool, dip_x: f32, dip_y: f32, dip_w: f32, dip_h: f32) {
        let cur = self.dirty_px(dip_x, dip_y, dip_w, dip_h);

        let is_lost_hr = |code: i32| -> bool {
            const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;
            const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
            const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
            matches!(
                code,
                D2DERR_RECREATE_TARGET | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET
            )
        };

        let sync = if vsync { self.present_interval } else { 0 };
        self.frame_slot = false;
        self.slot_wait_since = None;
        unsafe {
            if let Err(e) = self.dc.EndDraw(None, None) {
                if is_lost_hr(e.code().0) {
                    self.device_lost = true;
                    return;
                }
            }
        }
        self.queue_panel();

        if self.full_present_countdown > 0 {
            self.full_present_countdown -= 1;
            self.prev2_dirty_rect = self.prev_dirty_rect;
            self.prev_dirty_rect = Some(cur);
            self.presenter.submit(PresentJob { dirty: None, sync });
            return;
        }

        let dirty = match self.prev_dirty_rect {
            Some(prev) => union_rect(cur, prev),
            None => cur,
        };
        self.prev2_dirty_rect = self.prev_dirty_rect;
        self.prev_dirty_rect = Some(cur);
        let dirty = (dirty.right > dirty.left && dirty.bottom > dirty.top).then_some(dirty);
        self.presenter.submit(PresentJob { dirty, sync });
    }

    /// The display has taken the last frame, so the next may be drawn now (drawing sooner only
    /// queues it behind). After 100 ms without that (device trouble), draw anyway.
    pub fn frame_slot(&mut self) -> bool {
        if self.frame_slot {
            return true;
        }
        let Some(h) = self.frame_wait else {
            return true;
        };
        if unsafe { windows::Win32::System::Threading::WaitForSingleObject(h, 0) } == WAIT_OBJECT_0
        {
            self.frame_slot = true;
        } else {
            let since = *self.slot_wait_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() > std::time::Duration::from_millis(100) {
                self.frame_slot = true;
            }
        }
        self.frame_slot
    }

    /// The waitable object to sleep on until `frame_slot` (None once it is already there).
    pub fn frame_wait_handle(&self) -> Option<HANDLE> {
        self.frame_wait.filter(|_| !self.frame_slot)
    }

    /// A wait on `frame_wait_handle` returned it (and took its signal).
    pub fn take_frame_signal(&mut self) {
        self.frame_slot = true;
    }

    /// Frames stay on screen this many refreshes (a 60 fps target on a 165 Hz display: 2, so
    /// every frame lasts the same time instead of 2 or 3 refreshes in turn).
    pub fn set_present_interval(&mut self, n: u32, refresh_hz: u32) {
        self.present_interval = n.clamp(1, 4);
        // That long, and a margin.
        self.panel_hold = std::time::Duration::from_micros(
            1_300_000 * self.present_interval as u64 / refresh_hz.max(30) as u64,
        );
    }

    pub fn set_brush(&self, color: Rgba) {
        let color = match self.glow_pass.get() {
            Some((c, k)) => c.with_alpha(color.a * k),
            None => color,
        };
        unsafe {
            self.brush.SetColor(&color.to_d2d());
        }
    }

    /// Steps of `TextEdge::Glow` around a shape: how far (DIP, whole physical pixels) and how
    /// strong. The near ring carries it, the far one lets it fade out.
    fn glow_steps(&self) -> impl Iterator<Item = (f32, f32, f32)> {
        let k = self.px_scale();
        let near = (0.7 * k).round().max(1.0);
        let far = (1.4 * k).round().max(near + 1.0);
        const DIRS: [(f32, f32); 8] =
            [(0.0, -1.0), (0.7, -0.7), (1.0, 0.0), (0.7, 0.7), (0.0, 1.0), (-0.7, 0.7), (-1.0, 0.0), (-0.7, -0.7)];
        [(far, 0.10), (near, 0.26)].into_iter().flat_map(move |(d, a)| {
            DIRS.into_iter().map(move |(x, y)| ((x * d).round() / k, (y * d).round() / k, a))
        })
    }

    /// Draws an icon (main colour `col`), with the same glow around it as the text has.
    pub fn draw_with_glow(&self, col: Rgba, draw: impl Fn(&Self)) {
        if self.text_edge == TextEdge::Glow {
            let glow = self.ink(col).glow();
            for (dx, dy, a) in self.glow_steps() {
                self.glow_pass.set(Some((glow, a)));
                let at = Matrix3x2 { M32: dy, ..translation(self.island_dx + dx) };
                unsafe { self.dc.SetTransform(&at) };
                draw(self);
            }
            self.glow_pass.set(None);
            unsafe { self.dc.SetTransform(&translation(self.island_dx)) };
        }
        draw(self);
    }

    fn fill_rect_with(&self, x: f32, y: f32, w: f32, h: f32, r: f32, brush: &ID2D1LinearGradientBrush) {
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
            radiusX: r,
            radiusY: r,
        };
        unsafe { self.dc.FillRoundedRectangle(&rr, brush) };
    }

    /// A strip with every hue from left to right, at this saturation and full brightness.
    pub fn draw_hue_strip(&mut self, x: f32, y: f32, w: f32, h: f32, sat: f32) {
        let key = (sat * 100.0).round() as u8;
        if !self.hue_brushes.contains_key(&key) {
            let pure = [(1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 0, 0)];
            let at = |c: i32| 1.0 - sat * (1 - c) as f32;
            let stops: Vec<D2D1_GRADIENT_STOP> = pure
                .iter()
                .enumerate()
                .map(|(i, &(cr, cg, cb))| D2D1_GRADIENT_STOP {
                    position: i as f32 / 6.0,
                    color: Rgba::new(at(cr), at(cg), at(cb), 1.0).to_d2d(),
                })
                .collect();
            let Some(b) = self.make_linear_brush(&stops) else {
                return;
            };
            self.hue_brushes.insert(key, b);
        }
        let b = &self.hue_brushes[&key];
        unsafe {
            b.SetStartPoint(D2D_POINT_2F { x, y });
            b.SetEndPoint(D2D_POINT_2F { x: x + w, y });
        }
        self.fill_rect_with(x, y, w, h, h * 0.5, b);
    }

    /// Every shade of one hue: white to the pure colour from left to right, black at the bottom.
    pub fn draw_shade_plane(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, hue: Rgba) {
        if self.shade_brushes.is_none() {
            let veil = |from: Rgba, to: Rgba| {
                self.make_linear_brush(&[
                    D2D1_GRADIENT_STOP { position: 0.0, color: from.to_d2d() },
                    D2D1_GRADIENT_STOP { position: 1.0, color: to.to_d2d() },
                ])
            };
            let (white, black) = (Rgba::new(1.0, 1.0, 1.0, 1.0), Rgba::new(0.0, 0.0, 0.0, 1.0));
            self.shade_brushes = veil(white, white.with_alpha(0.0)).zip(veil(black.with_alpha(0.0), black));
        }
        let Some((white, black)) = &self.shade_brushes else {
            return;
        };
        unsafe {
            white.SetStartPoint(D2D_POINT_2F { x, y });
            white.SetEndPoint(D2D_POINT_2F { x: x + w, y });
            black.SetStartPoint(D2D_POINT_2F { x, y });
            black.SetEndPoint(D2D_POINT_2F { x, y: y + h });
        }
        self.fill_rounded_rect(x, y, w, h, r, hue);
        self.fill_rect_with(x, y, w, h, r, white);
        self.fill_rect_with(x, y, w, h, r, black);
    }

    pub fn fill_rounded_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgba) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        self.set_brush(color);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };
        unsafe {
            self.dc.FillRoundedRectangle(&rr, &self.brush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        stroke: f32,
        color: Rgba,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        self.set_brush(color);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };
        unsafe {
            self.dc.DrawRoundedRectangle(&rr, &self.brush, stroke, None);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if r <= 0.0 || color.a <= 0.001 {
            return;
        }
        self.set_brush(color);
        let el = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.dc.FillEllipse(&el, &self.brush);
        }
    }

    pub fn draw_circle(&self, cx: f32, cy: f32, r: f32, stroke: f32, color: Rgba) {
        if r <= 0.0 || color.a <= 0.001 {
            return;
        }
        self.set_brush(color);
        let el = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.dc.DrawEllipse(&el, &self.brush, stroke, None);
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, stroke: f32, color: Rgba) {
        self.set_brush(color);
        unsafe {
            self.dc.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                &self.brush,
                stroke,
                self.round_stroke.as_ref(),
            );
        }
    }

    pub fn draw_polyline(&self, pts: &[(f32, f32)], stroke_w: f32, color: Rgba) {
        if pts.len() < 2 || color.a <= 0.001 {
            return;
        }
        let (l, r) = pts.iter().fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
        if beside(self.bar_span, l, r - l) {
            return;
        }
        unsafe {
            let Ok(geo) = self.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: pts[0].0,
                    y: pts[0].1,
                },
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            for &(x, y) in &pts[1..] {
                sink.AddLine(D2D_POINT_2F { x, y });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.set_brush(color);
            self.dc
                .DrawGeometry(&geo, &self.brush, stroke_w, self.round_stroke.as_ref());
        }
    }

    /// Fills a closed polygon (one anti-aliased path, so no seams between parts).
    pub fn fill_polygon(&self, pts: &[(f32, f32)], color: Rgba) {
        if pts.len() < 3 || color.a <= 0.001 {
            return;
        }
        unsafe {
            let Ok(geo) = self.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(D2D_POINT_2F { x: pts[0].0, y: pts[0].1 }, D2D1_FIGURE_BEGIN_FILLED);
            for p in &pts[1..] {
                sink.AddLine(D2D_POINT_2F { x: p.0, y: p.1 });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.set_brush(color);
            self.dc.FillGeometry(&geo, &self.brush, None);
        }
    }

    /// Fills a rounded rect (x, y, w, h, radius), less an `inner` one (leaving a ring) and less the
    /// closed shape `hole` with a band of `hole_w` along its edge: what is behind shows there.
    pub fn fill_rounded_rect_cut(
        &self,
        outer: (f32, f32, f32, f32, f32),
        inner: Option<(f32, f32, f32, f32, f32)>,
        hole: &[(f32, f32)],
        hole_w: f32,
        color: Rgba,
    ) {
        let rounded = |(x, y, w, h, rad): (f32, f32, f32, f32, f32)| unsafe {
            let rad = rad.min(w * 0.5).min(h * 0.5).max(0.0);
            self.d2d_factory
                .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                    radiusX: rad,
                    radiusY: rad,
                })?
                .cast::<ID2D1Geometry>()
        };
        let minus = |a: &ID2D1Geometry, b: &ID2D1Geometry| unsafe {
            let out = self.d2d_factory.CreatePathGeometry()?;
            let sink = out.Open()?;
            a.CombineWithGeometry(b, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, &sink)?;
            sink.Close()?;
            out.cast::<ID2D1Geometry>()
        };
        let build = || -> windows::core::Result<ID2D1Geometry> {
            let mut geo = rounded(outer)?;
            if let Some(i) = inner {
                geo = minus(&geo, &rounded(i)?)?;
            }
            if hole.len() > 2 {
                unsafe {
                    let shape = self.d2d_factory.CreatePathGeometry()?;
                    let sink = shape.Open()?;
                    sink.BeginFigure(D2D_POINT_2F { x: hole[0].0, y: hole[0].1 }, D2D1_FIGURE_BEGIN_FILLED);
                    for p in &hole[1..] {
                        sink.AddLine(D2D_POINT_2F { x: p.0, y: p.1 });
                    }
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink.Close()?;
                    let band = self.d2d_factory.CreatePathGeometry()?;
                    let sink = band.Open()?;
                    shape.Widen(hole_w, self.round_stroke.as_ref(), None, 0.05, &sink)?;
                    sink.Close()?;
                    geo = minus(&minus(&geo, &band.cast()?)?, &shape.cast()?)?;
                }
            }
            Ok(geo)
        };
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let mut add = |v: f32| v.to_bits().hash(&mut h);
            let none = (0.0, 0.0, 0.0, 0.0, 0.0);
            for (x, y, w, h, rad) in [outer, inner.unwrap_or(none)] {
                [x, y, w, h, rad].into_iter().for_each(&mut add);
            }
            hole.iter().for_each(|p| {
                add(p.0);
                add(p.1);
            });
            add(hole_w);
            h.finish()
        };
        let mut cache = self.cut_cache.borrow_mut();
        if !cache.contains_key(&key) {
            let Ok(geo) = build() else { return };
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(key, geo);
        }
        if let Some(geo) = cache.get(&key) {
            self.set_brush(color);
            unsafe { self.dc.FillGeometry(geo, &self.brush, None) };
        }
    }

    pub fn fill_triangle(&self, p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), color: Rgba) {
        unsafe {
            let Ok(geo) = self.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(D2D_POINT_2F { x: p1.0, y: p1.1 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(D2D_POINT_2F { x: p2.0, y: p2.1 });
            sink.AddLine(D2D_POINT_2F { x: p3.0, y: p3.1 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.set_brush(color);
            self.dc.FillGeometry(&geo, &self.brush, None);
        }
    }

    pub fn push_rect_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            self.dc.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
    }

    pub fn pop_rect_clip(&self) {
        unsafe {
            self.dc.PopAxisAlignedClip();
        }
    }

    /// Composites everything drawn until `pop_layer` with a uniform `opacity` (Top Bar fade-in).
    /// The offscreen layer is only as big as `bounds` `(x, y, w, h)`, which the drawing must stay
    /// inside (unbounded, it covered the whole clip, often the whole bar canvas).
    pub fn push_opacity_layer_in(&self, opacity: f32, bounds: (f32, f32, f32, f32)) {
        self.push_layer_in(opacity, None, bounds);
    }

    fn push_layer_in(
        &self,
        opacity: f32,
        mask: Option<&ID2D1LinearGradientBrush>,
        (x, y, w, h): (f32, f32, f32, f32),
    ) {
        use windows::Win32::Graphics::Direct2D::{
            ID2D1Layer, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE,
            D2D1_LAYER_PARAMETERS1,
        };
        let mut params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w.max(0.0),
                bottom: y + h.max(0.0),
            },
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: translation(0.0),
            opacity: opacity.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(mask.and_then(|b| b.cast().ok())),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.dc.PushLayer(&params, None::<&ID2D1Layer>);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    /// Composites what is drawn in the box until `pop_layer` with its right end fading out, and
    /// its left end too once `moved` DIPs of it have scrolled away.
    pub fn push_side_fade(&mut self, x: f32, y: f32, w: f32, h: f32, moved: f32) {
        const FADE: f32 = 16.0;
        let part = (FADE / w.max(1.0)).min(0.5);
        if self.side_fade.as_ref().is_none_or(|(p, _)| *p != part) {
            let stop = |position, a| D2D1_GRADIENT_STOP {
                position,
                color: Rgba::new(1.0, 1.0, 1.0, a).to_d2d(),
            };
            self.side_fade = self
                .make_linear_brush(&[stop(0.0, 0.0), stop(part, 1.0), stop(1.0 - part, 1.0), stop(1.0, 0.0)])
                .map(|b| (part, b));
        }
        let mask = self.side_fade.as_ref().map(|(_, b)| b);
        if let Some(b) = mask {
            unsafe {
                b.SetStartPoint(D2D_POINT_2F { x: x - (FADE - moved).clamp(0.0, FADE), y });
                b.SetEndPoint(D2D_POINT_2F { x: x + w, y });
            }
        }
        self.push_layer_in(1.0, mask, (x, y, w, h));
    }

    pub fn pop_layer(&self) {
        unsafe {
            self.dc.PopLayer();
        }
    }

    fn make_linear_brush(&self, stops: &[D2D1_GRADIENT_STOP]) -> Option<ID2D1LinearGradientBrush> {
        unsafe {
            let sc: ID2D1GradientStopCollection = ID2D1RenderTarget::CreateGradientStopCollection(
                &self.dc,
                stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
            .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F { x: 0.0, y: 0.0 },
                endPoint: D2D_POINT_2F { x: 1.0, y: 1.0 },
            };
            self.dc.CreateLinearGradientBrush(&props, None, &sc).ok()
        }
    }

    fn make_radial_brush(&self, stops: &[D2D1_GRADIENT_STOP]) -> Option<ID2D1RadialGradientBrush> {
        unsafe {
            let sc: ID2D1GradientStopCollection = ID2D1RenderTarget::CreateGradientStopCollection(
                &self.dc,
                stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
            .ok()?;
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: D2D_POINT_2F { x: 0.0, y: 0.0 },
                gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                radiusX: 1.0,
                radiusY: 1.0,
            };
            self.dc.CreateRadialGradientBrush(&props, None, &sc).ok()
        }
    }

    fn ensure_capsule_brushes(
        &mut self,
        preset: &str,
        glass_alpha: f32,
        specular: f32,
        is_studio: bool,
        art_tint: Option<Rgba>,
    ) {
        let has_live_blur = self.backdrop.is_some();
        let preset_id = match preset {
            "frosted" => 1u8,
            "smoked" | "navy" | "pink" | "silver" | "custom" => 2u8,
            "crystal" => 3u8,
            _ => 0u8,
        };
        let alpha = glass_alpha.clamp(0.20, 0.92);
        let spec = specular.clamp(0.0, 1.0);
        let key_of = |c: Option<Rgba>| c.map_or(0, |c| 0x8000_0000 | c.rgb_key());
        let (tint_rgb, tone_rgb) = (key_of(art_tint), key_of(self.tone));
        let key = CapsuleStopKey {
            preset_id,
            alpha_q: (alpha * 100.0).round() as u8,
            spec_q: (spec * 100.0).round() as u8,
            is_studio,
            has_live_blur,
            tint_rgb,
            tone_rgb,
            art_q: if art_tint.is_some() { (self.art_strength * 100.0).round() as u8 } else { 0 },
        };
        if self.capsule_brushes.as_ref().map(|c| c.key) == Some(key) {
            return;
        }

        let mix_rgb = |a: (f32, f32, f32), b: (f32, f32, f32), t: f32, out_a: f32| -> Rgba {
            let t = t.min(1.0);
            Rgba::new(
                (a.0 + (b.0 - a.0) * t).clamp(0.0, 1.0),
                (a.1 + (b.1 - a.1) * t).clamp(0.0, 1.0),
                (a.2 + (b.2 - a.2) * t).clamp(0.0, 1.0),
                out_a,
            )
        };

        // Harmonized dominant album-art color palette (when playing with Ambient Glow ON),
        // or signature cool-blue Liquid Glass default when idle/Studio.
        // Without artwork a coloured preset colours the rims and highlights with its brightest shade.
        let wt_rgb = art_tint.map(|c| (c.r, c.g, c.b)).or_else(|| {
            self.tone.map(|t| {
                let m = t.r.max(t.g).max(t.b).max(0.001);
                (t.r / m, t.g / m, t.b / m)
            })
        });
        let studio_floor = if is_studio { 0.05 } else { 0.0 };
        let is_liquid = preset_id == 0;
        let boost = if is_liquid { 1.35 } else { 1.0 };

        let art_k = if art_tint.is_some() { self.art_strength } else { 1.0 };
        let (c_top, c_mid, c_bot) = match preset_id {
            1 => {
                // Frosted: milky
                let a_top = (alpha * 0.62 + 0.14 + studio_floor).min(0.88);
                let a_mid = (alpha * 0.68 + 0.16 + studio_floor).min(0.90);
                let a_bot = (alpha * 0.72 + 0.18 + studio_floor).min(0.92);
                if let Some(w) = wt_rgb {
                    (
                        mix_rgb((0.46, 0.50, 0.58), w, 0.40 * art_k, a_top),
                        mix_rgb((0.34, 0.38, 0.46), w, 0.36 * art_k, a_mid),
                        mix_rgb((0.26, 0.30, 0.38), w, 0.32 * art_k, a_bot),
                    )
                } else {
                    (
                        Rgba::u8(112, 124, 146, a_top),
                        Rgba::u8(82, 92, 112, a_mid),
                        Rgba::u8(62, 72, 92, a_bot),
                    )
                }
            }
            2 => {
                // Smoked
                let a_top = (alpha * 0.76 + 0.28).min(0.95);
                let a_mid = (alpha * 0.82 + 0.30).min(0.96);
                let a_bot = (alpha * 0.86 + 0.32).min(0.97);
                if let Some(w) = wt_rgb {
                    (
                        mix_rgb((0.06, 0.07, 0.10), w, 0.24 * art_k, a_top),
                        mix_rgb((0.035, 0.04, 0.065), w, 0.18 * art_k, a_mid),
                        mix_rgb((0.02, 0.025, 0.04), w, 0.14 * art_k, a_bot),
                    )
                } else {
                    (
                        Rgba::u8(16, 18, 26, a_top),
                        Rgba::u8(9, 11, 17, a_mid),
                        Rgba::u8(5, 7, 11, a_bot),
                    )
                }
            }
            3 => {
                // Crystal
                let a_top = (alpha * 0.22 + studio_floor * 0.6).clamp(0.05, 0.34);
                let a_mid = (alpha * 0.30 + studio_floor).clamp(0.08, 0.48);
                let a_bot = (alpha * 0.24 + studio_floor * 0.6).clamp(0.06, 0.36);
                if let Some(w) = wt_rgb {
                    (
                        mix_rgb((1.0, 1.0, 1.0), w, 0.56 * art_k, a_top),
                        mix_rgb((0.08, 0.12, 0.18), w, 0.46 * art_k, a_mid),
                        mix_rgb((0.92, 0.96, 1.0), w, 0.60 * art_k, a_bot),
                    )
                } else {
                    (
                        Rgba::u8(190, 224, 255, a_top),
                        Rgba::u8(24, 38, 60, a_mid),
                        Rgba::u8(160, 220, 255, a_bot),
                    )
                }
            }
            _ => {
                // Liquid (default flagship glass)
                let t = ((alpha - 0.20) / 0.68).clamp(0.0, 1.0);
                let mid_a = if has_live_blur {
                    (0.10 + t * 0.44 + studio_floor).clamp(0.10, 0.62)
                } else {
                    (0.32 + t * 0.48 + studio_floor).clamp(0.32, 0.86)
                };
                if let Some(w) = wt_rgb {
                    (
                        mix_rgb((1.0, 1.0, 1.0), w, 0.54 * art_k, (mid_a * 0.52).clamp(0.07, 0.36)),
                        mix_rgb((0.05, 0.07, 0.11), w, 0.38 * art_k, mid_a),
                        mix_rgb((0.94, 0.97, 1.0), w, 0.60 * art_k, (mid_a * 0.54).clamp(0.08, 0.38)),
                    )
                } else {
                    (
                        Rgba::u8(185, 224, 255, (mid_a * 0.46).clamp(0.06, 0.32)),
                        Rgba::u8(14, 22, 36, mid_a),
                        Rgba::u8(145, 212, 255, (mid_a * 0.50).clamp(0.07, 0.34)),
                    )
                }
            }
        };

        // Coloured preset: as see-through as Smoked, in its own colour
        let (c_top, c_mid, c_bot) = match self.tone {
            Some(t) => {
                // The album art's tint blends in as much as it does in Smoked
                let shade = |k: f32, mix: f32, a: f32| {
                    let c = (t.r * k, t.g * k, t.b * k);
                    let w = art_tint.map_or(c, |w| (w.r, w.g, w.b));
                    mix_rgb(c, w, mix, a)
                };
                (
                    shade(1.28, 0.24 * art_k, c_top.a),
                    shade(1.0, 0.18 * art_k, c_mid.a),
                    shade(0.74, 0.14 * art_k, c_bot.a),
                )
            }
            None => (c_top, c_mid, c_bot),
        };

        let base = self.make_linear_brush(&[
            D2D1_GRADIENT_STOP { position: 0.0, color: c_top.to_d2d() },
            D2D1_GRADIENT_STOP { position: if is_liquid { 0.42 } else { 0.55 }, color: c_mid.to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: c_bot.to_d2d() },
        ]);

        let scrim_top = if preset_id == 2 { 0.22 } else { 0.08 };
        let scrim_bot = if preset_id == 2 { 0.44 } else { 0.22 };
        // Over the artwork: near black, or a deep shade of the preset's colour
        let scrim_c = |r: u8, g: u8, b: u8, a: f32| match self.tone {
            Some(t) => Rgba::new(t.r * 0.5, t.g * 0.5, t.b * 0.5, a),
            None => Rgba::u8(r, g, b, a),
        };
        let scrim = self.make_linear_brush(&[
            D2D1_GRADIENT_STOP { position: 0.0, color: scrim_c(8, 12, 22, scrim_top).to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: scrim_c(6, 10, 18, scrim_bot).to_d2d() },
        ]);

        let (sheen, caustic, cap_fresnel, inner_bevel, rim) = if spec > 0.02 {
            let sheen_mid = if let Some(w) = wt_rgb {
                mix_rgb((1.0, 1.0, 1.0), w, 0.45, (0.11 * spec * boost).min(0.20))
            } else {
                Rgba::u8(175, 228, 255, (0.09 * spec * boost).min(0.18))
            };
            let s = self.make_radial_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: Rgba::new(1.0, 1.0, 1.0, (0.28 * spec * boost).min(0.46)).to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.42, color: sheen_mid.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: Rgba::new(1.0, 1.0, 1.0, 0.0).to_d2d() },
            ]);
            let (ca, cf, ib) = if is_liquid || preset_id == 3 {
                let (ca0, ca1, cf0, cf1, ib_mid, ib_bot) = if let Some(w) = wt_rgb {
                    (
                        mix_rgb((1.0, 1.0, 1.0), w, 0.42, (0.34 * spec).min(0.42)),
                        mix_rgb((1.0, 1.0, 1.0), w, 0.58, (0.12 * spec).min(0.16)),
                        mix_rgb((1.0, 1.0, 1.0), w, 0.34, (0.28 * spec).min(0.34)),
                        mix_rgb((1.0, 1.0, 1.0), w, 0.52, (0.08 * spec).min(0.12)),
                        mix_rgb((0.05, 0.08, 0.14), w, 0.25, 0.14 * spec),
                        mix_rgb((1.0, 1.0, 1.0), w, 0.44, 0.36 * spec),
                    )
                } else {
                    (
                        Rgba::u8(215, 244, 255, (0.32 * spec).min(0.38)),
                        Rgba::u8(150, 218, 255, (0.10 * spec).min(0.14)),
                        Rgba::u8(230, 246, 255, (0.28 * spec).min(0.32)),
                        Rgba::u8(165, 224, 255, (0.07 * spec).min(0.10)),
                        Rgba::u8(12, 22, 38, 0.14 * spec),
                        Rgba::u8(210, 240, 255, 0.34 * spec),
                    )
                };
                (
                    self.make_radial_brush(&[
                        D2D1_GRADIENT_STOP { position: 0.0, color: ca0.to_d2d() },
                        D2D1_GRADIENT_STOP { position: 0.50, color: ca1.to_d2d() },
                        D2D1_GRADIENT_STOP { position: 1.0, color: Rgba::new(1.0, 1.0, 1.0, 0.0).to_d2d() },
                    ]),
                    self.make_radial_brush(&[
                        D2D1_GRADIENT_STOP { position: 0.0, color: cf0.to_d2d() },
                        D2D1_GRADIENT_STOP { position: 0.55, color: cf1.to_d2d() },
                        D2D1_GRADIENT_STOP { position: 1.0, color: Rgba::new(1.0, 1.0, 1.0, 0.0).to_d2d() },
                    ]),
                    self.make_linear_brush(&[
                        D2D1_GRADIENT_STOP { position: 0.0, color: Rgba::new(1.0, 1.0, 1.0, 0.28 * spec).to_d2d() },
                        D2D1_GRADIENT_STOP { position: 0.5, color: ib_mid.to_d2d() },
                        D2D1_GRADIENT_STOP { position: 1.0, color: ib_bot.to_d2d() },
                    ]),
                )
            } else {
                (None, None, None)
            };
            let (rim1, rim3, rim4) = if let Some(w) = wt_rgb {
                let comp = (
                    (w.0 * 0.65 + w.2 * 0.35).clamp(0.0, 1.0),
                    (w.1 * 0.85 + 0.15).clamp(0.0, 1.0),
                    (w.2 * 0.65 + w.0 * 0.35).clamp(0.0, 1.0),
                );
                (
                    mix_rgb((1.0, 1.0, 1.0), w, 0.54, (0.42 * spec * boost).min(0.62)),
                    mix_rgb((1.0, 1.0, 1.0), comp, 0.42, (0.28 * spec * boost).min(0.44)),
                    mix_rgb((1.0, 1.0, 1.0), w, 0.38, (0.72 * spec * boost).min(0.90)),
                )
            } else {
                (
                    Rgba::u8(168, 232, 255, (0.36 * spec * boost).min(0.55)),
                    Rgba::u8(255, 218, 200, (0.26 * spec * boost).min(0.40)),
                    Rgba::u8(226, 246, 255, (0.68 * spec * boost).min(0.88)),
                )
            };
            let rm = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: Rgba::new(1.0, 1.0, 1.0, (0.78 * spec * boost).min(0.95)).to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.28, color: rim1.to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.54, color: Rgba::new(1.0, 1.0, 1.0, (0.14 * spec).min(0.22)).to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.78, color: rim3.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: rim4.to_d2d() },
            ]);
            (s, ca, cf, ib, rm)
        } else {
            (None, None, None, None, None)
        };

        self.capsule_brushes = Some(CapsuleBrushCache {
            key,
            base,
            scrim,
            sheen,
            caustic,
            cap_fresnel,
            inner_bevel,
            rim,
        });
    }

    /// Draws the signature multi-layer Liquid Glass capsule purely on GPU via Direct2D
    /// using cached Gradient Brushes + BitmapBrush (ZERO per-frame COM allocations!).
    /// Automatically shifts all glass layers (body, sheen, caustic, fresnel & prism rim)
    /// to match the dominant color of the active song's album artwork when Ambient Glow is on!
    #[allow(clippy::too_many_arguments)]
    pub fn draw_liquid_capsule(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        preset: &str,
        glass_alpha: f32,
        specular: f32,
        shadow_intensity: f32,
        is_studio: bool,
        ambient_art: Option<&DecodedArt>,
        ambient_opacity: f32,
    ) {
        self.draw_glass(
            (x, y, w, h, r),
            None,
            preset,
            glass_alpha,
            specular,
            shadow_intensity,
            is_studio,
            ambient_art,
            ambient_opacity,
        );
    }

    fn fill_shadow(&mut self, layers: &[ShadowLayer]) {
        for &((x, y, w, h), rad, a) in layers {
            self.fill_rounded_rect(x, y, w, h, rad, Rgba::new(0.0, 0.0, 0.0, a));
        }
    }

    /// `draw_liquid_capsule` in the rounded rect `(x, y, w, h, r)`, or in `shape` (its fill and its
    /// edge line) when given: the rect is then only where the light falls.
    #[allow(clippy::too_many_arguments)]
    fn draw_glass(
        &mut self,
        (x, y, w, h, r): (f32, f32, f32, f32, f32),
        shape: Option<(&ID2D1Geometry, &ID2D1Geometry)>,
        preset: &str,
        glass_alpha: f32,
        specular: f32,
        shadow_intensity: f32,
        is_studio: bool,
        ambient_art: Option<&DecodedArt>,
        ambient_opacity: f32,
    ) {
        use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE};
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);

        // 1. 6-layer cubic-feathered Gaussian drop shadow (33% fewer GPU fills than 9-layer, silky smooth!)
        let sh = shadow_intensity.clamp(0.0, 1.0);
        if sh > 0.005 {
            // The soft default, then clearly darker towards 100 %
            let sh = sh * (1.0 + (sh - 0.45).max(0.0) * 3.0);
            let glass = (x, y, w, h);
            let layers: [_; SHADOW_LAYERS] = std::array::from_fn(|i| shadow_layer(i, glass, rad, sh));
            if let Some((l, t, r, b)) = shadow_core(glass, rad, self.px_scale()) {
                // Where every layer covers the glass whole, one fill stands for them all; the
                // layers themselves are drawn only around it. Whole pixels: no seam.
                let clear = layers.iter().fold(1.0, |c, (_, _, a)| c * (1.0 - a));
                self.set_brush(Rgba::new(0.0, 0.0, 0.0, 1.0 - clear));
                unsafe {
                    self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                    self.dc.FillRectangle(&D2D_RECT_F { left: l, top: t, right: r, bottom: b }, &self.brush);
                    self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                let (x0, y0, x1, y1) = (x - 40.0, y - 40.0, x + w + 40.0, y + h + 40.0);
                for (left, top, right, bottom) in [(x0, y0, l, y1), (r, y0, x1, y1), (l, y0, r, t), (l, b, r, y1)] {
                    unsafe { self.dc.PushAxisAlignedClip(&D2D_RECT_F { left, top, right, bottom }, D2D1_ANTIALIAS_MODE_ALIASED) };
                    self.fill_shadow(&layers);
                    self.pop_rect_clip();
                }
            } else {
                self.fill_shadow(&layers);
            }
        }

        let ambient_opacity = ambient_opacity * self.art_strength;
        let art_tint = if ambient_opacity > 0.01 {
            ambient_art.map(|a| a.tint)
        } else {
            None
        };
        self.ensure_capsule_brushes(preset, glass_alpha, specular, is_studio, art_tint);
        let Some(ref cache) = self.capsule_brushes else {
            return;
        };
        let is_liquid = cache.key.preset_id == 0;
        let is_crystal = cache.key.preset_id == 3;
        let spec = specular.clamp(0.0, 1.0);

        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };

        // The fills and lines below in the rounded rect, or in the given shape.
        macro_rules! fill {
            ($brush:expr) => {
                match shape {
                    Some((geo, _)) => self.dc.FillGeometry(geo, $brush, None),
                    None => self.dc.FillRoundedRectangle(&rr, $brush),
                }
            };
        }
        unsafe {
            // 2. Base glass gradient fill (reusing cached brush — 0 COM alloc!)
            if let Some(ref brush) = cache.base {
                brush.SetStartPoint(D2D_POINT_2F { x, y });
                brush.SetEndPoint(D2D_POINT_2F {
                    x: x + w * if is_liquid { 0.12 } else { 0.35 },
                    y: y + h,
                });
                fill!(brush);
            }

            // 3. Subtle translucent music video / album artwork sheen inside the glass capsule
            // Uses pre-built ID2D1BitmapBrush -> FillRoundedRectangle (NO PushLayer offscreen target!)
            if let Some(art) = ambient_art {
                if ambient_opacity > 0.01 {
                    if let Some(ref bg_brush) = art.backdrop_brush {
                        // Crystal is the clear one: barely any artwork in it
                        let bg_op = if is_crystal {
                            (ambient_opacity * 0.15).clamp(0.0, 0.20)
                        } else if is_liquid {
                            (ambient_opacity * 0.45).clamp(0.0, 0.55)
                        } else {
                            ambient_opacity.clamp(0.0, 0.90)
                        };
                        // Aspect-preserving center-crop ("cover") so the blurred album art NEVER
                        // stretches when morphing between compact pill and expanded Now Playing!
                        let scale =
                            (w / art.backdrop_w.max(1.0)).max(h / art.backdrop_h.max(1.0));
                        let drawn_w = art.backdrop_w * scale;
                        let drawn_h = art.backdrop_h * scale;
                        let mat = Matrix3x2 {
                            M11: scale,
                            M12: 0.0,
                            M21: 0.0,
                            M22: scale,
                            M31: x + (w - drawn_w) * 0.5,
                            M32: y + (h - drawn_h) * 0.5,
                        };
                        bg_brush.SetTransform(&mat);
                        bg_brush.SetOpacity(bg_op);
                        fill!(bg_brush);

                        if let Some(scrim) = cache.scrim.as_ref().filter(|_| !is_crystal) {
                            scrim.SetStartPoint(D2D_POINT_2F { x, y });
                            scrim.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                            fill!(scrim);
                        }
                    } else {
                        let tint = art.tint;
                        let amb_stops = [
                            D2D1_GRADIENT_STOP { position: 0.0, color: tint.with_alpha(0.24).to_d2d() },
                            D2D1_GRADIENT_STOP { position: 1.0, color: tint.with_alpha(0.0).to_d2d() },
                        ];
                        if let Some(brush) = self.make_radial_brush(&amb_stops) {
                            brush.SetCenter(D2D_POINT_2F { x: x + w * 0.22, y: y + h * 0.38 });
                            brush.SetRadiusX(w * 0.65);
                            brush.SetRadiusY(h * 0.85);
                            fill!(&brush);
                        }
                    }
                }
            }

            // 4. Liquid Glass 3D Lens Optics (all reusing cached GPU brushes — 0 COM allocs!)
            if spec > 0.02 {
                if let Some(ref brush) = cache.sheen {
                    brush.SetCenter(D2D_POINT_2F { x: x + w * 0.5, y: y - h * 0.06 });
                    brush.SetRadiusX(w * 0.62);
                    brush.SetRadiusY((h * 0.52).max(22.0));
                    // It ends there: nothing to paint below.
                    self.push_rect_clip(x - 20.0, y - 20.0, w + 40.0, 22.0 + (h * 0.46).max(22.0 - h * 0.06));
                    fill!(brush);
                    self.pop_rect_clip();
                }

                if let Some(ref brush) = cache.caustic {
                    brush.SetCenter(D2D_POINT_2F { x: x + w * 0.5, y: y + h + h * 0.14 });
                    brush.SetRadiusX(w * 0.56);
                    brush.SetRadiusY((h * 0.52).max(20.0));
                    fill!(brush);
                }

                if let Some(ref brush) = cache.cap_fresnel {
                    let rx = (rad * 1.15).max(16.0);
                    let ry = (h * 0.62).max(18.0);
                    brush.SetRadiusX(rx);
                    brush.SetRadiusY(ry);
                    for cap_x in [x + 2.0, x + w - 2.0] {
                        brush.SetCenter(D2D_POINT_2F { x: cap_x, y: y + h * 0.52 });
                        fill!(brush);
                    }
                }

                if let Some(brush) = cache.inner_bevel.as_ref().filter(|_| shape.is_none()) {
                    let inner_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x + 2.2,
                            top: y + 2.2,
                            right: (x + w - 2.2).max(x + 3.0),
                            bottom: (y + h - 2.2).max(y + 3.0),
                        },
                        radiusX: (rad - 2.2).max(1.0),
                        radiusY: (rad - 2.2).max(1.0),
                    };
                    brush.SetStartPoint(D2D_POINT_2F { x, y });
                    brush.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                    self.dc.DrawRoundedRectangle(&inner_rr, brush, 1.6, None);
                }

                if is_liquid && shape.is_none() {
                    let outer_rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x - 0.5,
                            top: y - 0.5,
                            right: x + w + 0.5,
                            bottom: y + h + 0.5,
                        },
                        radiusX: rad + 0.5,
                        radiusY: rad + 0.5,
                    };
                    self.set_brush(Rgba::u8(8, 16, 30, 0.30));
                    self.dc.DrawRoundedRectangle(&outer_rr, &self.brush, 1.0, None);
                }

                if let Some(ref brush) = cache.rim {
                    brush.SetStartPoint(D2D_POINT_2F { x, y });
                    brush.SetEndPoint(D2D_POINT_2F { x: x + w, y: y + h });
                    let stroke = if is_liquid { 1.35 } else { 1.15 };
                    match shape {
                        Some((_, edge)) => self.dc.DrawGeometry(edge, brush, stroke, None),
                        None => self.dc.DrawRoundedRectangle(&rr, brush, stroke, None),
                    }
                }
            }
        }
    }

    /// Draws decoded album art with automatic black-bar trim + crisp `object-fit: cover` center-crop
    /// via single-pass `ID2D1BitmapBrush` + `FillRoundedRectangle` (ZERO `PushLayer` / offscreen surface!).
    pub fn draw_art_cover(&self, art: &DecodedArt, x: f32, y: f32, w: f32, h: f32, r: f32) {
        self.draw_art_cover_alpha(art, x, y, w, h, r, 1.0);
    }

    /// `draw_art_cover` at an opacity (the brush's: no offscreen layer).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_art_cover_alpha(&self, art: &DecodedArt, x: f32, y: f32, w: f32, h: f32, r: f32, opacity: f32) {
        let cr = art.content_rect;
        let cw = (cr.right - cr.left).max(1.0);
        let ch = (cr.bottom - cr.top).max(1.0);
        let src_aspect = cw / ch;
        let dst_aspect = (w / h.max(1.0)).max(0.01);

        let src = if src_aspect > dst_aspect {
            let keep_w = ch * dst_aspect;
            let dx = (cw - keep_w) * 0.5;
            D2D_RECT_F {
                left: cr.left + dx,
                top: cr.top,
                right: cr.right - dx,
                bottom: cr.bottom,
            }
        } else {
            let keep_h = cw / dst_aspect;
            let dy = (ch - keep_h) * 0.5;
            D2D_RECT_F {
                left: cr.left,
                top: cr.top + dy,
                right: cr.right,
                bottom: cr.bottom - dy,
            }
        };

        let sw = (src.right - src.left).max(1.0);
        let sh = (src.bottom - src.top).max(1.0);
        let sx = w / sw;
        let sy = h / sh;
        let mat = Matrix3x2 {
            M11: sx,
            M12: 0.0,
            M21: 0.0,
            M22: sy,
            M31: x - src.left * sx,
            M32: y - src.top * sy,
        };
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };
        unsafe {
            art.art_brush.SetTransform(&mat);
            art.art_brush.SetOpacity(opacity.clamp(0.0, 1.0));
            self.dc.FillRoundedRectangle(&rr, &art.art_brush);
        }
    }

    fn ensure_wic(&mut self) -> Option<&IWICImagingFactory> {
        if self.wic.is_none() {
            self.wic = unsafe {
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
            };
        }
        self.wic.as_ref()
    }

    /// Decodes raw PNG/JPEG/WebP album artwork bytes straight into a downscaled (<=160px) GPU ID2D1BitmapBrush,
    /// auto-trims YouTube/Shorts black bars, and pre-builds a 7KB blurred backdrop brush!
    pub fn decode_art(&mut self, bytes: &[u8]) -> Option<DecodedArt> {
        self.decode_image(bytes, true)
    }

    /// Decodes an icon whole. `decode_art` would take its see-through margin for black bars, cut it
    /// off and blow the rest up, which blurs an icon made for exactly the pixels it is drawn on.
    pub fn decode_icon(&mut self, bytes: &[u8]) -> Option<DecodedArt> {
        self.decode_image(bytes, false)
    }

    fn decode_image(&mut self, bytes: &[u8], trim_bars: bool) -> Option<DecodedArt> {
        let wic = self.ensure_wic()?.clone();
        unsafe {
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = wic
                .CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnDemand,
                )
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;

            let mut orig_w = 0u32;
            let mut orig_h = 0u32;
            let _ = frame.GetSize(&mut orig_w, &mut orig_h);
            if orig_w == 0 || orig_h == 0 || orig_w > 4096 || orig_h > 4096 {
                return None;
            }

            // Downscale oversized 1080p/2048px album covers to <=160px BEFORE pixel copy & GPU upload!
            // Cuts VRAM from up to 16 MB down to ~100 KB with crisp Fant filtering.
            const MAX_ART_DIM: u32 = 160;
            let source: IWICBitmapSource = if orig_w > MAX_ART_DIM || orig_h > MAX_ART_DIM {
                let scale = (MAX_ART_DIM as f32) / (orig_w.max(orig_h) as f32);
                let tw = ((orig_w as f32 * scale).round() as u32).max(1);
                let th = ((orig_h as f32 * scale).round() as u32).max(1);
                let scaler = wic.CreateBitmapScaler().ok()?;
                scaler
                    .Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)
                    .ok()?;
                scaler.into()
            } else {
                frame.into()
            };

            let converter = wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &source,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;

            let mut w = 0u32;
            let mut h = 0u32;
            let _ = converter.GetSize(&mut w, &mut h);
            if w == 0 || h == 0 {
                return None;
            }

            let mut content_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w as f32,
                bottom: h as f32,
            };
            let mut tint = Rgba::u8(56, 189, 248, 1.0);
            let mut backdrop_brush: Option<ID2D1BitmapBrush> = None;
            let mut is_placeholder_icon = false;
            let mut luma = 0.0f32;

            const BW: u32 = 48;
            const BH: u32 = 48;
            let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };

            let art_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let stride = w * 4;
            let mut pixels = vec![0u8; (stride * h) as usize];
            let copied_ok = converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .is_ok();
            if copied_ok {
                is_placeholder_icon = is_transparent_corner_square_icon(&pixels, w, h);
                let (l, t, r, b) = if trim_bars {
                    detect_content_bounds(&pixels, w, h)
                } else {
                    (0, 0, w, h)
                };
                content_rect = D2D_RECT_F {
                    left: l as f32,
                    top: t as f32,
                    right: r as f32,
                    bottom: b as f32,
                };
                tint = sample_average_tint(&pixels, w, h, l, t, r, b);
                luma = mean_luma(&pixels, w, l, t, r, b);

                let blurred = build_blurred_backdrop(&pixels, w, h, l, t, r, b, BW, BH);
                if let Ok(bg_bmp) = self.dc.CreateBitmap(
                    windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                        width: BW,
                        height: BH,
                    },
                    Some(blurred.as_ptr() as *const _),
                    BW * 4,
                    &art_props,
                ) {
                    let bg_base: ID2D1Bitmap = bg_bmp.into();
                    if let Ok(bb) = ID2D1RenderTarget::CreateBitmapBrush(
                        &self.dc,
                        &bg_base,
                        Some(&brush_props),
                        None,
                    ) {
                        backdrop_brush = Some(bb);
                    }
                }
            }

            let bmp1 = if copied_ok {
                self.dc
                    .CreateBitmap(
                        windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                            width: w,
                            height: h,
                        },
                        Some(pixels.as_ptr() as *const _),
                        stride,
                        &art_props,
                    )
                    .ok()?
            } else {
                self.dc.CreateBitmapFromWicBitmap(&converter, None).ok()?
            };
            let bmp: ID2D1Bitmap = bmp1.into();
            let art_brush =
                ID2D1RenderTarget::CreateBitmapBrush(&self.dc, &bmp, Some(&brush_props), None)
                    .ok()?;

            Some(DecodedArt {
                art_brush,
                backdrop_brush,
                backdrop_w: BW as f32,
                backdrop_h: BH as f32,
                content_rect,
                tint,
                luma,
                is_placeholder_icon,
            })
        }
    }

    fn get_text_format(
        &mut self,
        family: &str,
        size: f32,
        weight: u16,
        align: TextAlign,
        wrap: bool,
    ) -> Option<IDWriteTextFormat> {
        let fam_key = FontFamilyKey::from_name(family);
        let key = TextFormatKey {
            family: fam_key,
            size_tenths: (size * 10.0).round() as u32,
            weight,
            align,
            wrap,
        };
        if let Some(fmt) = self.format_cache.get(&key) {
            return Some(fmt.clone());
        }
        if self.format_cache.len() > 64 {
            self.format_cache.clear();
        }

        let use_embedded = matches!(key.family, FontFamilyKey::Inter | FontFamilyKey::Jakarta);
        if use_embedded {
            self.ensure_embedded_fonts();
        }
        let wide_family = to_wide(key.family.as_str());
        let wide_locale = [b'e' as u16, b'n' as u16, b'-' as u16, b'U' as u16, b'S' as u16, 0];

        unsafe {
            let font_col = if use_embedded {
                self.custom_fonts.as_ref()
            } else {
                None
            };
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    PCWSTR(wide_family.as_ptr()),
                    font_col,
                    DWRITE_FONT_WEIGHT(weight.clamp(100, 900) as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size.max(8.0),
                    PCWSTR(wide_locale.as_ptr()),
                )
                .ok()?;

            let ta = match align {
                TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = fmt.SetTextAlignment(ta);
            if matches!(key.family, FontFamilyKey::Custom(_)) {
                // Some fonts ask for lines twice as tall: every one sits where Segoe would.
                let _ = fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * 1.33, size * 1.06);
            }
            let _ = fmt.SetParagraphAlignment(if wrap {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            });
            let _ = fmt.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });

            if !wrap {
                if let Ok(ellipsis) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trim = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trim, &ellipsis);
                }
            }

            self.format_cache.insert(key, fmt.clone());
            Some(fmt)
        }
    }

    pub fn measure_text_width(&mut self, text: &str, family: &str, size: f32, weight: u16) -> f32 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        0xffu8.hash(&mut h);
        family.hash(&mut h);
        (size * 10.0).round().to_bits().hash(&mut h);
        weight.hash(&mut h);
        let cache_key = h.finish();
        if let Some(&w) = self.width_cache.get(&cache_key) {
            return w;
        }
        let Some(fmt) = self.get_text_format(family, size, weight, TextAlign::Left, false) else {
            return text.len() as f32 * size * 0.55;
        };
        let measured = with_utf16(text, |wide| unsafe {
            let Ok(layout): Result<IDWriteTextLayout, _> =
                self.dwrite.CreateTextLayout(wide, &fmt, 2000.0, 100.0)
            else {
                return text.len() as f32 * size * 0.55;
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                return metrics.widthIncludingTrailingWhitespace;
            }
            text.len() as f32 * size * 0.55
        });
        if self.width_cache.len() >= 256 {
            self.width_cache.clear();
        }
        self.width_cache.insert(cache_key, measured);
        measured
    }

    /// Where each character of `text` starts, and where the last one ends (DIP from the first).
    pub fn caret_stops(&mut self, text: &str, family: &str, size: f32, weight: u16) -> Vec<f32> {
        let Some(fmt) = self.get_text_format(family, size, weight, TextAlign::Left, false) else {
            return vec![0.0; text.chars().count() + 1];
        };
        with_utf16(text, |wide| unsafe {
            let layout = self.dwrite.CreateTextLayout(wide, &fmt, 20000.0, 100.0).ok();
            let mut at = 0u32;
            let stop = |unit: u32| {
                let (mut x, mut y, mut m) = (0.0, 0.0, Default::default());
                if let Some(l) = &layout {
                    let _ = l.HitTestTextPosition(unit, false, &mut x, &mut y, &mut m);
                }
                x
            };
            let mut xs: Vec<f32> = text
                .chars()
                .map(|c| {
                    let x = stop(at);
                    at += c.len_utf16() as u32;
                    x
                })
                .collect();
            xs.push(stop(at));
            xs
        })
    }

    /// Every font on this PC that can write text, by name, after the built-in ones.
    pub fn font_families(&self) -> Vec<FontFamily> {
        let mut list: Vec<FontFamily> = Vec::new();
        unsafe {
            let mut col: Option<IDWriteFontCollection> = None;
            let _ = self.dwrite.GetSystemFontCollection(&mut col, false);
            let Some(col) = col else {
                return list;
            };
            let has = |font: &IDWriteFont, c: char| font.HasCharacter(c as u32).is_ok_and(|b| b.as_bool());
            for i in 0..col.GetFontFamilyCount() {
                let found = || -> windows::core::Result<Option<FontFamily>> {
                    let family = col.GetFontFamily(i)?;
                    let font = family.GetFirstMatchingFont(
                        DWRITE_FONT_WEIGHT(400),
                        DWRITE_FONT_STRETCH_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                    )?;
                    // Symbols only, or no Latin letters: the app could not be read in it.
                    if font.IsSymbolFont().as_bool() || !has(&font, 'a') || !has(&font, '0') {
                        return Ok(None);
                    }
                    let names = family.GetFamilyNames()?;
                    let (mut at, mut exists) = (0u32, BOOL(0));
                    names.FindLocaleName(windows::core::w!("en-us"), &mut at, &mut exists)?;
                    if !exists.as_bool() {
                        at = 0;
                    }
                    let mut name = vec![0u16; names.GetStringLength(at)? as usize + 1];
                    names.GetString(at, &mut name)?;
                    name.pop();
                    let name = String::from_utf16_lossy(&name);
                    Ok(Some(FontFamily { viet: has(&font, '\u{1ec7}'), name }))
                };
                list.extend(found().ok().flatten());
            }
        }
        list
    }

    /// Draws an authentic Apple Liquid Glass circular button using cached GPU gradient brushes (0 COM allocs/frame!).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glass_circle_btn(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        hovered: bool,
        active: bool,
        primary: bool,
        accent: Rgba,
    ) {
        let key = GlassBtnKey {
            is_circle: true,
            hovered,
            active,
            primary,
            accent_rgb: 0,
        };

        if !self.btn_brushes.contains_key(&key) {
            if self.btn_brushes.len() > 32 {
                self.btn_brushes.clear();
            }
            let _ = accent;
            let (top_col, mid_col, bot_col, rim_top, rim_bot) = if primary {
                let h: f32 = if hovered { 0.09 } else { 0.0 };
                (
                    Rgba::new(1.0, 1.0, 1.0, (0.38f32 + h).min(0.55)),
                    Rgba::new(1.0, 1.0, 1.0, 0.22 + h * 0.6),
                    Rgba::new(1.0, 1.0, 1.0, 0.14 + h * 0.5),
                    Rgba::new(1.0, 1.0, 1.0, if hovered { 0.82 } else { 0.68 }),
                    Rgba::new(1.0, 1.0, 1.0, 0.22),
                )
            } else if active {
                let h = if hovered { 0.08 } else { 0.0 };
                (
                    Rgba::new(1.0, 1.0, 1.0, 0.30 + h),
                    Rgba::new(1.0, 1.0, 1.0, 0.18 + h * 0.7),
                    Rgba::new(1.0, 1.0, 1.0, 0.11 + h * 0.5),
                    Rgba::new(1.0, 1.0, 1.0, if hovered { 0.68 } else { 0.56 }),
                    Rgba::new(1.0, 1.0, 1.0, 0.20),
                )
            } else {
                let h = if hovered { 0.11 } else { 0.0 };
                (
                    Rgba::new(1.0, 1.0, 1.0, 0.22 + h),
                    Rgba::new(1.0, 1.0, 1.0, 0.11 + h * 0.7),
                    Rgba::new(1.0, 1.0, 1.0, 0.06 + h * 0.5),
                    Rgba::new(1.0, 1.0, 1.0, if hovered { 0.52 } else { 0.34 }),
                    Rgba::new(1.0, 1.0, 1.0, 0.10),
                )
            };

            let fill_b = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: top_col.to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.48, color: mid_col.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: bot_col.to_d2d() },
            ]);
            let rim_b = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: rim_top.to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.52, color: rim_bot.to_d2d() },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: Rgba::new(1.0, 1.0, 1.0, if primary { 0.38 } else { 0.22 }).to_d2d(),
                },
            ]);
            if let (Some(fb), Some(rb)) = (fill_b, rim_b) {
                self.btn_brushes.insert(key, (fb, rb));
            }
        }

        if let Some((fill_b, rim_b)) = self.btn_brushes.get(&key) {
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            let rim_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: (r - 0.55).max(1.0),
                radiusY: (r - 0.55).max(1.0),
            };
            unsafe {
                fill_b.SetStartPoint(D2D_POINT_2F { x: cx, y: cy - r });
                fill_b.SetEndPoint(D2D_POINT_2F { x: cx, y: cy + r });
                self.dc.FillEllipse(&ell, fill_b);

                rim_b.SetStartPoint(D2D_POINT_2F { x: cx, y: cy - r });
                rim_b.SetEndPoint(D2D_POINT_2F { x: cx, y: cy + r });
                self.dc
                    .DrawEllipse(&rim_ell, rim_b, if primary { 1.25 } else { 1.0 }, None);
            }
        }
    }

    /// Draws an authentic Apple Liquid Glass pill/badge surface using cached GPU gradient brushes (0 COM allocs/frame!).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glass_pill_btn(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rad: f32,
        hovered: bool,
        active: bool,
        accent: Rgba,
    ) {
        let key = GlassBtnKey {
            is_circle: false,
            hovered,
            active,
            primary: false,
            accent_rgb: 0,
        };

        if !self.btn_brushes.contains_key(&key) {
            if self.btn_brushes.len() > 32 {
                self.btn_brushes.clear();
            }
            let _ = accent;
            let (top_col, bot_col, rim_top, rim_bot) = if active {
                let hv = if hovered { 0.08 } else { 0.0 };
                (
                    Rgba::new(1.0, 1.0, 1.0, 0.28 + hv),
                    Rgba::new(1.0, 1.0, 1.0, 0.13 + hv * 0.6),
                    Rgba::new(1.0, 1.0, 1.0, if hovered { 0.66 } else { 0.54 }),
                    Rgba::new(1.0, 1.0, 1.0, 0.18),
                )
            } else {
                let hv = if hovered { 0.10 } else { 0.0 };
                (
                    Rgba::new(1.0, 1.0, 1.0, 0.18 + hv),
                    Rgba::new(1.0, 1.0, 1.0, 0.07 + hv * 0.6),
                    Rgba::new(1.0, 1.0, 1.0, if hovered { 0.44 } else { 0.28 }),
                    Rgba::new(1.0, 1.0, 1.0, 0.10),
                )
            };
            let fill_b = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: top_col.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: bot_col.to_d2d() },
            ]);
            let rim_b = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: rim_top.to_d2d() },
                D2D1_GRADIENT_STOP { position: 0.55, color: rim_bot.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: Rgba::new(1.0, 1.0, 1.0, 0.18).to_d2d() },
            ]);
            if let (Some(fb), Some(rb)) = (fill_b, rim_b) {
                self.btn_brushes.insert(key, (fb, rb));
            }
        }

        if let Some((fill_b, rim_b)) = self.btn_brushes.get(&key) {
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: rad,
                radiusY: rad,
            };
            let inner_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + 0.5,
                    top: y + 0.5,
                    right: x + w - 0.5,
                    bottom: y + h - 0.5,
                },
                radiusX: (rad - 0.5).max(1.0),
                radiusY: (rad - 0.5).max(1.0),
            };
            unsafe {
                fill_b.SetStartPoint(D2D_POINT_2F { x, y });
                fill_b.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                self.dc.FillRoundedRectangle(&rr, fill_b);

                rim_b.SetStartPoint(D2D_POINT_2F { x, y });
                rim_b.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                self.dc.DrawRoundedRectangle(&inner_rr, rim_b, 1.0, None);
            }
        }
    }

    /// Renders a multi-layer Apple Liquid Glass inner panel (translucent glass body, curved top
    /// specular sheen, bottom album-art caustic glow, inner bevel & prismatic diagonal glass rim)
    /// with ZERO per-frame COM allocations!
    #[allow(clippy::too_many_arguments)]
    pub fn draw_liquid_glass_panel(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rad: f32,
        tint: Rgba,
        specular_intensity: f32,
    ) {
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let spec = specular_intensity.clamp(0.0, 1.0);
        let tint_rgb = tint.rgb_key();
        let spec_q = (spec * 100.0).round() as u8;

        let need_rebuild = match self.glass_panel_brushes {
            Some(ref c) => c.tint_rgb != tint_rgb || c.spec_q != spec_q,
            None => true,
        };
        if need_rebuild {
            let body = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: Rgba::new(
                        0.72 + tint.r * 0.28,
                        0.76 + tint.g * 0.24,
                        0.82 + tint.b * 0.18,
                        0.15 + 0.05 * spec,
                    )
                    .to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.48,
                    color: Rgba::new(tint.r * 0.18, tint.g * 0.18, tint.b * 0.22, 0.22).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: Rgba::new(
                        0.50 + tint.r * 0.50,
                        0.55 + tint.g * 0.45,
                        0.62 + tint.b * 0.38,
                        0.11 + 0.04 * spec,
                    )
                    .to_d2d(),
                },
            ]);
            let sheen = self.make_radial_brush(&[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.22 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.06 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.0).to_d2d(),
                },
            ]);
            let caustic = self.make_radial_brush(&[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: tint.with_alpha(0.18 * (0.4 + 0.6 * spec)).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: tint.with_alpha(0.0).to_d2d(),
                },
            ]);
            let bevel = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.22 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.35,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.0).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: Rgba::new(0.0, 0.0, 0.0, 0.12).to_d2d(),
                },
            ]);
            let rim = self.make_linear_brush(&[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.16 + 0.36 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.45,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.08 + 0.06 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.80,
                    color: tint.with_alpha(0.12 + 0.18 * spec).to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: Rgba::new(1.0, 1.0, 1.0, 0.14 + 0.22 * spec).to_d2d(),
                },
            ]);
            self.glass_panel_brushes = Some(GlassPanelCache {
                tint_rgb,
                spec_q,
                body,
                sheen,
                caustic,
                bevel,
                rim,
            });
        }

        let r_clamped = rad.min(w * 0.5).min(h * 0.5).max(1.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: r_clamped,
            radiusY: r_clamped,
        };
        let bevel_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + 1.5,
                top: y + 1.5,
                right: x + w - 1.5,
                bottom: y + h - 1.5,
            },
            radiusX: (r_clamped - 1.5).max(1.0),
            radiusY: (r_clamped - 1.5).max(1.0),
        };
        let rim_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + 0.5,
                top: y + 0.5,
                right: x + w - 0.5,
                bottom: y + h - 0.5,
            },
            radiusX: (r_clamped - 0.5).max(1.0),
            radiusY: (r_clamped - 0.5).max(1.0),
        };

        if let Some(ref c) = self.glass_panel_brushes {
            unsafe {
                if let Some(ref b) = c.body {
                    b.SetStartPoint(D2D_POINT_2F { x, y });
                    b.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                    self.dc.FillRoundedRectangle(&rr, b);
                }
                if let Some(ref sh) = c.sheen {
                    sh.SetCenter(D2D_POINT_2F {
                        x: x + w * 0.5,
                        y: y - h * 0.15,
                    });
                    sh.SetRadiusX(w * 0.58);
                    sh.SetRadiusY(h * 0.62);
                    self.dc.FillRoundedRectangle(&rr, sh);
                }
                if let Some(ref ca) = c.caustic {
                    ca.SetCenter(D2D_POINT_2F {
                        x: x + w * 0.5,
                        y: y + h * 1.15,
                    });
                    ca.SetRadiusX(w * 0.52);
                    ca.SetRadiusY(h * 0.58);
                    self.dc.FillRoundedRectangle(&rr, ca);
                }
                if let Some(ref bv) = c.bevel {
                    bv.SetStartPoint(D2D_POINT_2F { x, y });
                    bv.SetEndPoint(D2D_POINT_2F { x, y: y + h });
                    self.dc.DrawRoundedRectangle(&bevel_rr, bv, 1.0, None);
                }
                if let Some(ref rm) = c.rim {
                    rm.SetStartPoint(D2D_POINT_2F { x, y });
                    rm.SetEndPoint(D2D_POINT_2F {
                        x: x + w,
                        y: y + h,
                    });
                    self.dc.DrawRoundedRectangle(&rim_rr, rm, 1.05, None);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        family: &str,
        size: f32,
        weight: u16,
        color: Rgba,
        align: TextAlign,
        crisp_shadow: bool,
    ) {
        self.draw_text_snapped(
            text,
            x.round(),
            y.round(),
            w,
            h,
            family,
            size,
            weight,
            color,
            align,
            crisp_shadow,
        );
    }

    /// Physical pixels per DIP.
    pub fn px_scale(&self) -> f32 {
        (self.dpi / 96.0).max(0.5)
    }

    /// Like `draw_text`, but snaps x and y to physical pixels (smooth sub-DIP marquee scrolling).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_px(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        family: &str,
        size: f32,
        weight: u16,
        color: Rgba,
        align: TextAlign,
        crisp_shadow: bool,
    ) {
        let k = (self.dpi / 96.0).max(0.5);
        self.draw_text_snapped(
            text,
            (x * k).round() / k,
            (y * k).round() / k,
            w,
            h,
            family,
            size,
            weight,
            color,
            align,
            crisp_shadow,
        );
    }

    /// Like `draw_text`, but snaps Y to the physical pixel grid (not whole DIPs), so stacked
    /// lines look identical at fractional scaling (e.g. 175%: a 14-DIP step is 24.5 px).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_line(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        family: &str,
        size: f32,
        weight: u16,
        color: Rgba,
        align: TextAlign,
        crisp_shadow: bool,
    ) {
        let k = (self.dpi / 96.0).max(0.5);
        self.draw_text_snapped(
            text,
            x.round(),
            (y * k).round() / k,
            w,
            h,
            family,
            size,
            weight,
            color,
            align,
            crisp_shadow,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_snapped(
        &mut self,
        text: &str,
        sx: f32,
        sy: f32,
        w: f32,
        h: f32,
        family: &str,
        size: f32,
        weight: u16,
        color: Rgba,
        align: TextAlign,
        crisp_shadow: bool,
    ) {
        if text.is_empty() || w <= 1.0 || h <= 1.0 || color.a <= 0.001 || beside(self.bar_span, sx, w) {
            return;
        }
        let raw = color;
        let color = self.ink(raw);
        // Dark text of its own colour (on an accent button) already has what it needs behind it.
        let own_dark = raw == color && color.is_dark();
        let edge = if crisp_shadow && !own_dark { self.text_edge } else { TextEdge::None };
        let Some(fmt) = self.get_text_format(family, size, weight, align, false) else {
            return;
        };
        with_utf16(text, |wide| unsafe {
            let Ok(layout) = self.dwrite.CreateTextLayout(wide, &fmt, w, h) else {
                return;
            };
            // Clip only text that spills out of its box: a clip per text costs the GPU far more
            // than the text itself (a calendar's 42 day numbers took ~5 ms a frame).
            let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            let fits = layout.GetMetrics(&mut m).is_ok()
                && m.left >= -0.5
                && m.top >= -0.5
                && m.left + m.widthIncludingTrailingWhitespace.max(m.width) <= w + 0.5
                && m.top + m.height <= h + 0.5;
            let opts = if fits {
                D2D1_DRAW_TEXT_OPTIONS_NONE
            } else {
                D2D1_DRAW_TEXT_OPTIONS_CLIP
            };
            if edge == TextEdge::Glow {
                let glow = color.glow();
                for (dx, dy, a) in self.glow_steps() {
                    self.set_brush(glow.with_alpha(glow.a * a));
                    self.dc.DrawTextLayout(D2D_POINT_2F { x: sx + dx, y: sy + dy }, &layout, &self.brush, opts);
                }
            } else if edge == TextEdge::Shadow && !color.is_dark() {
                self.set_brush(Rgba::new(0.0, 0.0, 0.0, 0.54 * color.a));
                self.dc.DrawTextLayout(
                    D2D_POINT_2F {
                        x: sx,
                        y: sy + 0.85,
                    },
                    &layout,
                    &self.brush,
                    opts,
                );
            }
            self.set_brush(color);
            self.dc.DrawTextLayout(D2D_POINT_2F { x: sx, y: sy }, &layout, &self.brush, opts);
        });
    }
}

/// Detects browser fallback app icons (Chrome, Edge, Brave, Opera, Cốc Cốc):
/// square icons whose 4 corners are completely transparent (alpha < 20), unlike opaque album art.
fn is_transparent_corner_square_icon(pixels: &[u8], w: u32, h: u32) -> bool {
    if w < 16 || h < 16 || (w as i32 - h as i32).abs() > 2 {
        return false;
    }
    let alpha_at = |x: u32, y: u32| -> u8 {
        let idx = ((y * w + x) * 4 + 3) as usize;
        pixels.get(idx).copied().unwrap_or(255)
    };
    let corners = [
        (0, 0),
        (w - 1, 0),
        (0, h - 1),
        (w - 1, h - 1),
        (1, 1),
        (w - 2, 1),
        (1, h - 2),
        (w - 2, h - 2),
    ];
    corners.iter().all(|&(x, y)| alpha_at(x, y) < 20)
}

/// Automatically trims black letterbox (top/bottom) and pillarbox (left/right) bars
/// from YouTube 4:3/16:9 and YouTube Shorts thumbnails while protecting dark album covers.
fn detect_content_bounds(pixels: &[u8], w: u32, h: u32) -> (u32, u32, u32, u32) {
    if w < 16 || h < 16 {
        return (0, 0, w, h);
    }

    let is_dark = |x: u32, y: u32| -> bool {
        let idx = ((y * w + x) * 4) as usize;
        if idx + 2 >= pixels.len() {
            return true;
        }
        pixels[idx] < 16 && pixels[idx + 1] < 16 && pixels[idx + 2] < 16
    };

    let row_is_bar = |y: u32| -> bool {
        let step = (w / 32).max(1);
        let mut dark = 0u32;
        let mut total = 0u32;
        let mut x = 0;
        while x < w {
            if is_dark(x, y) {
                dark += 1;
            }
            total += 1;
            x += step;
        }
        total > 0 && (dark * 100 / total) >= 92
    };

    let col_is_bar = |x: u32| -> bool {
        let step = (h / 32).max(1);
        let mut dark = 0u32;
        let mut total = 0u32;
        let mut y = 0;
        while y < h {
            if is_dark(x, y) {
                dark += 1;
            }
            total += 1;
            y += step;
        }
        total > 0 && (dark * 100 / total) >= 92
    };

    let mut top = 0u32;
    while top < h / 2 && row_is_bar(top) {
        top += 1;
    }
    let mut bottom = h;
    while bottom > h / 2 && bottom > top + 1 && row_is_bar(bottom - 1) {
        bottom -= 1;
    }

    let mut left = 0u32;
    while left < w / 2 && col_is_bar(left) {
        left += 1;
    }
    let mut right = w;
    while right > w / 2 && right > left + 1 && col_is_bar(right - 1) {
        right -= 1;
    }

    // Safety fallback if the artwork itself is pitch-black
    if right.saturating_sub(left) < w / 4 || bottom.saturating_sub(top) < h / 4 {
        return (0, 0, w, h);
    }
    (left, top, right, bottom)
}

/// Builds a tiny pre-blurred & slightly saturated PBGRA backdrop texture for buttery 240Hz glass bleed.
#[allow(clippy::too_many_arguments)]
fn build_blurred_backdrop(
    pixels: &[u8],
    w: u32,
    h: u32,
    l: u32,
    t: u32,
    r: u32,
    b: u32,
    bw: u32,
    bh: u32,
) -> Vec<u8> {
    let cw = (r.saturating_sub(l)).max(1);
    let ch = (b.saturating_sub(t)).max(1);

    let src_aspect = cw as f32 / ch as f32;
    let dst_aspect = bw as f32 / bh as f32;
    let (sl, st, sw, sh) = if src_aspect > dst_aspect {
        let keep_w = ch as f32 * dst_aspect;
        (l as f32 + (cw as f32 - keep_w) * 0.5, t as f32, keep_w, ch as f32)
    } else {
        let keep_h = cw as f32 / dst_aspect;
        (l as f32, t as f32 + (ch as f32 - keep_h) * 0.5, cw as f32, keep_h)
    };

    let mut buf = vec![0u8; (bw * bh * 4) as usize];
    for dy in 0..bh {
        let sy = (st + ((dy as f32 + 0.5) / bh as f32) * sh).clamp(0.0, (h - 1) as f32) as u32;
        for dx in 0..bw {
            let sx = (sl + ((dx as f32 + 0.5) / bw as f32) * sw).clamp(0.0, (w - 1) as f32) as u32;
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((dy * bw + dx) * 4) as usize;
            if si + 3 < pixels.len() {
                buf[di] = pixels[si];
                buf[di + 1] = pixels[si + 1];
                buf[di + 2] = pixels[si + 2];
                buf[di + 3] = 255;
            }
        }
    }

    let mut tmp = vec![0u8; buf.len()];
    for _ in 0..2 {
        for y in 0..bh {
            for x in 0..bw {
                let mut sb = 0u32;
                let mut sg = 0u32;
                let mut sr = 0u32;
                let mut cnt = 0u32;
                let x0 = x.saturating_sub(3);
                let x1 = (x + 3).min(bw - 1);
                for kx in x0..=x1 {
                    let i = ((y * bw + kx) * 4) as usize;
                    sb += buf[i] as u32;
                    sg += buf[i + 1] as u32;
                    sr += buf[i + 2] as u32;
                    cnt += 1;
                }
                let o = ((y * bw + x) * 4) as usize;
                tmp[o] = (sb / cnt) as u8;
                tmp[o + 1] = (sg / cnt) as u8;
                tmp[o + 2] = (sr / cnt) as u8;
                tmp[o + 3] = 255;
            }
        }
        for y in 0..bh {
            let y0 = y.saturating_sub(3);
            let y1 = (y + 3).min(bh - 1);
            for x in 0..bw {
                let mut sb = 0u32;
                let mut sg = 0u32;
                let mut sr = 0u32;
                let mut cnt = 0u32;
                for ky in y0..=y1 {
                    let i = ((ky * bw + x) * 4) as usize;
                    sb += tmp[i] as u32;
                    sg += tmp[i + 1] as u32;
                    sr += tmp[i + 2] as u32;
                    cnt += 1;
                }
                let o = ((y * bw + x) * 4) as usize;
                buf[o] = (sb / cnt) as u8;
                buf[o + 1] = (sg / cnt) as u8;
                buf[o + 2] = (sr / cnt) as u8;
                buf[o + 3] = 255;
            }
        }
    }

    for px in buf.as_chunks_mut::<4>().0 {
        let b = px[0] as f32;
        let g = px[1] as f32;
        let r = px[2] as f32;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        px[0] = (luma + (b - luma) * 1.35).clamp(0.0, 255.0) as u8;
        px[1] = (luma + (g - luma) * 1.35).clamp(0.0, 255.0) as u8;
        px[2] = (luma + (r - luma) * 1.35).clamp(0.0, 255.0) as u8;
        px[3] = 255;
    }

    buf
}

/// Mean luminance (0..1) of the BGRA pixels inside the content bounds `l..r`, `t..b`.
fn mean_luma(pixels: &[u8], w: u32, l: u32, t: u32, r: u32, b: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut count = 0u32;
    let mut y = t;
    while y < b {
        let mut x = l;
        while x < r {
            let idx = ((y * w + x) * 4) as usize;
            if idx + 3 < pixels.len() {
                let pb = pixels[idx] as f32 / 255.0;
                let pg = pixels[idx + 1] as f32 / 255.0;
                let pr = pixels[idx + 2] as f32 / 255.0;
                sum += 0.2126 * pr + 0.7152 * pg + 0.0722 * pb;
                count += 1;
            }
            x += 2;
        }
        y += 2;
    }
    if count == 0 {
        0.0
    } else {
        sum / count as f32
    }
}

/// Extracts the dominant vibrant color from trimmed album art using 12 hue buckets
/// weighted by saturation^2 and balanced luminance (so glass tints pop richly instead of muddy grey/brown!).
fn sample_average_tint(
    pixels: &[u8],
    w: u32,
    _h: u32,
    l: u32,
    t: u32,
    r: u32,
    b: u32,
) -> Rgba {
    let cw = (r.saturating_sub(l)).max(1);
    let ch = (b.saturating_sub(t)).max(1);
    let step_x = (cw / 24).max(1);
    let step_y = (ch / 24).max(1);

    let mut bins = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 12];
    let mut avg_r = 0.0f32;
    let mut avg_g = 0.0f32;
    let mut avg_b = 0.0f32;
    let mut count = 0u64;

    let mut y = t;
    while y < b {
        let mut x = l;
        while x < r {
            let idx = ((y * w + x) * 4) as usize;
            if idx + 3 < pixels.len() {
                let pb = pixels[idx] as f32 / 255.0;
                let pg = pixels[idx + 1] as f32 / 255.0;
                let pr = pixels[idx + 2] as f32 / 255.0;
                avg_r += pr;
                avg_g += pg;
                avg_b += pb;
                count += 1;

                let max = pr.max(pg).max(pb);
                let min = pr.min(pg).min(pb);
                let delta = max - min;
                if max >= 0.10 && min <= 0.92 && delta >= 0.04 {
                    let lum = (max + min) * 0.5;
                    let sat = delta / (1.0 - (2.0 * lum - 1.0).abs()).max(0.001);
                    if sat >= 0.14 {
                        let mut hue = if (max - pr).abs() < 1e-5 {
                            60.0 * (((pg - pb) / delta) % 6.0)
                        } else if (max - pg).abs() < 1e-5 {
                            60.0 * (((pb - pr) / delta) + 2.0)
                        } else {
                            60.0 * (((pr - pg) / delta) + 4.0)
                        };
                        if hue < 0.0 {
                            hue += 360.0;
                        }
                        let bin = ((hue / 30.0) as usize) % 12;
                        let wt = (0.20 + sat * sat * 3.2) * (1.0 - (lum - 0.5).abs() * 1.1).max(0.18);
                        bins[bin].0 += wt;
                        bins[bin].1 += pr * wt;
                        bins[bin].2 += pg * wt;
                        bins[bin].3 += pb * wt;
                    }
                }
            }
            x += step_x;
        }
        y += step_y;
    }

    if count == 0 {
        return Rgba::u8(56, 189, 248, 1.0);
    }

    let mut best_idx = 0usize;
    let mut best_score = 0.0f32;
    for i in 0..12 {
        let prev = (i + 11) % 12;
        let next = (i + 1) % 12;
        let score = bins[i].0 + 0.35 * (bins[prev].0 + bins[next].0);
        if score > best_score {
            best_score = score;
            best_idx = i;
        }
    }

    let (mut fr, mut fg, mut fb) = if bins[best_idx].0 > 0.8 {
        let wsum = bins[best_idx].0;
        (bins[best_idx].1 / wsum, bins[best_idx].2 / wsum, bins[best_idx].3 / wsum)
    } else {
        let inv = 1.0 / (count as f32);
        (avg_r * inv, avg_g * inv, avg_b * inv)
    };

    // Vibrancy boost so album-art glass tint looks luminous & authentic
    let luma = 0.299 * fr + 0.587 * fg + 0.114 * fb;
    fr = (luma + (fr - luma) * 1.32).clamp(0.0, 1.0);
    fg = (luma + (fg - luma) * 1.32).clamp(0.0, 1.0);
    fb = (luma + (fb - luma) * 1.32).clamp(0.0, 1.0);

    Rgba::new(fr, fg, fb, 1.0)
}

fn load_embedded_fonts(
    dwrite: &IDWriteFactory,
) -> (
    Option<IDWriteInMemoryFontFileLoader>,
    Option<IDWriteFontCollection>,
) {
    unsafe {
        let Ok(factory5): Result<IDWriteFactory5, _> = dwrite.cast() else {
            return (None, None);
        };
        let Ok(loader) = factory5.CreateInMemoryFontFileLoader() else {
            return (None, None);
        };
        if factory5.RegisterFontFileLoader(&loader).is_err() {
            return (None, None);
        }
        let Ok(builder) = factory5.CreateFontSetBuilder() else {
            return (Some(loader), None);
        };
        for bytes in [FONT_INTER, FONT_JAKARTA] {
            if let Ok(ff) = loader.CreateInMemoryFontFileReference(
                &factory5,
                bytes.as_ptr() as *const _,
                bytes.len() as u32,
                None,
            ) {
                let _ = builder.AddFontFile(&ff);
            }
        }
        let Ok(font_set) = builder.CreateFontSet() else {
            return (Some(loader), None);
        };
        let Ok(col1) = factory5.CreateFontCollectionFromFontSet(&font_set) else {
            return (Some(loader), None);
        };
        let col: Option<IDWriteFontCollection> = col1.cast().ok();
        (Some(loader), col)
    }
}

const SHADOW_LAYERS: usize = 6;

/// Its rect (x, y, w, h), corner radius and opacity.
type ShadowLayer = ((f32, f32, f32, f32), f32, f32);

/// One layer of the shadow under the glass `(x, y, w, h)`.
fn shadow_layer(i: usize, (x, y, w, h): (f32, f32, f32, f32), rad: f32, sh: f32) -> ShadowLayer {
    let t = (i as f32 + 0.5) / (SHADOW_LAYERS as f32);
    let inv = 1.0 - t;
    let spread_x = inv * 9.0;
    let spread_top = inv * 5.0;
    let spread_bot = inv * 10.5;
    let y_off = inv * 5.8 + 1.0;
    (
        (x - spread_x, y - spread_top + y_off, w + spread_x * 2.0, h + spread_top + spread_bot),
        rad + spread_x * 0.85,
        sh * (0.018 + 0.095 * t * t),
    )
}

/// Where every shadow layer covers the glass whole, on whole pixels (`k` per DIP): left, top, right,
/// bottom. None for glass too small to be worth it.
fn shadow_core((x, y, w, h): (f32, f32, f32, f32), rad: f32, k: f32) -> Option<(f32, f32, f32, f32)> {
    let snap = |v: f32| (v * k).ceil() / k;
    let (l, t) = (snap(x + rad + 8.0), snap(y + 2.0));
    let (r, b) = (snap(x + w - rad - 8.0), snap(y + h));
    (r - l > 60.0 && b - t > 60.0).then_some((l, t, r, b))
}

/// Whether a piece `w` wide at `x` lies wholly beside the clipped span (left, right), its shadow
/// and glow included.
fn beside(span: Option<(f32, f32)>, x: f32, w: f32) -> bool {
    const MARGIN: f32 = 30.0;
    span.is_some_and(|(l, r)| x + w + MARGIN < l || x - MARGIN > r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_cannot_show_in_the_repainted_part_is_left_out() {
        let span = Some((500.0, 700.0));
        assert!(beside(span, 100.0, 80.0) && beside(span, 900.0, 80.0));
        assert!(!beside(span, 520.0, 40.0) && !beside(span, 100.0, 900.0));
        // Its shadow may still reach in.
        assert!(!beside(span, 400.0, 90.0) && !beside(span, 710.0, 90.0));
        // The whole bar is drawn.
        assert!(!beside(None, 100.0, 80.0));
    }

    #[test]
    fn the_shadow_core_is_inside_every_layer_and_on_whole_pixels() {
        for k in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for (glass, rad) in [((411.3, 0.0, 504.7, 371.2), 26.0), ((8.0, 6.4, 300.0, 90.6), 45.0), ((0.0, 8.0, 700.0, 80.0), 0.0)] {
                let (l, t, r, b) = shadow_core(glass, rad, k).unwrap();
                for v in [l, t, r, b] {
                    assert!((v * k - (v * k).round()).abs() < 0.01, "{v} at {k}");
                }
                for i in 0..SHADOW_LAYERS {
                    let ((x, y, w, h), round, _) = shadow_layer(i, glass, rad, 1.0);
                    // Between the corners the layer is a plain rect.
                    assert!(l >= x + round && r <= x + w - round, "layer {i} sides at {k}");
                    assert!(t >= y && b <= y + h, "layer {i} top and bottom at {k}");
                }
            }
        }
        assert!(shadow_core((0.0, 0.0, 120.0, 32.0), 16.0, 1.75).is_none());
    }
}
