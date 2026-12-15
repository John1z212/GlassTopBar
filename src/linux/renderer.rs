use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::os::unix::io::AsRawFd;
#[cfg(target_os = "linux")]
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::shape::ShapeContext;
use swash::zeno::Vector;
use swash::{CacheKey, FontRef, GlyphId};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint,
    Path, PathBuilder, Pattern, Pixmap, Point, RadialGradient, Rect, SpreadMode, Stroke, Transform,
};

static NEXT_ART_ID: AtomicU64 = AtomicU64::new(1);

static FONT_INTER: &[u8] = include_bytes!("../../fonts/Inter.ttf");
static FONT_JAKARTA: &[u8] = include_bytes!("../../fonts/PlusJakartaSans.ttf");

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

    #[allow(dead_code)]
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

    fn to_skia(self) -> Color {
        Color::from_rgba(
            self.r.clamp(0.0, 1.0),
            self.g.clamp(0.0, 1.0),
            self.b.clamp(0.0, 1.0),
            self.a.clamp(0.0, 1.0),
        )
        .unwrap_or(Color::TRANSPARENT)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl DirtyRect {
    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.w).max(other.x + other.w);
        let y1 = (self.y + self.h).max(other.y + other.h);
        Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClipRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl ClipRect {
    fn intersect(self, other: Self) -> Self {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        let x1 = self.x1.min(other.x1).max(x0);
        let y1 = self.y1.min(other.y1).max(y0);
        Self { x0, y0, x1, y1 }
    }

    fn contains_box(self, bx0: f32, by0: f32, bx1: f32, by1: f32) -> bool {
        bx0 >= self.x0 as f32
            && by0 >= self.y0 as f32
            && bx1 <= self.x1 as f32
            && by1 <= self.y1 as f32
    }
}

pub struct DecodedArt {
    id: u64,
    art_pixmap: Pixmap,
    backdrop_pixmap: Pixmap,
    pub tint: Rgba,
    /// Mean luminance (0..1) of the image, used to keep white text readable over a bright art tint.
    pub luma: f32,
    pub is_placeholder_icon: bool,
}

struct MmapFont {
    ptr: *mut libc::c_void,
    len: usize,
}

impl MmapFont {
    fn open(path: &str) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED || ptr.is_null() {
            return None;
        }
        Some(Self { ptr, len })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
    }
}

impl Drop for MmapFont {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.ptr, self.len);
            }
        }
    }
}

enum FontData {
    Static(&'static [u8]),
    Mmap(MmapFont),
}

impl FontData {
    fn bytes(&self) -> &[u8] {
        match self {
            FontData::Static(b) => b,
            FontData::Mmap(m) => m.as_slice(),
        }
    }
}

struct FontEntry {
    data: FontData,
    offset: u32,
    key: CacheKey,
    has_wght: bool,
}

impl FontEntry {
    fn from_bytes(data: FontData, index: usize) -> Option<Self> {
        let f = FontRef::from_index(data.bytes(), index)?;
        let offset = f.offset;
        let key = f.key;
        let has_wght = f.variations().find_by_tag(swash::tag_from_bytes(b"wght")).is_some();
        Some(Self {
            data,
            offset,
            key,
            has_wght,
        })
    }

    fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: self.data.bytes(),
            offset: self.offset,
            key: self.key,
        }
    }
}

#[derive(Clone, Copy)]
struct ShapedGlyph {
    font_idx: u16,
    glyph_id: GlyphId,
    x: f32,
    y: f32,
}

struct ShapedRun {
    text: String,
    family: String,
    glyphs: Vec<ShapedGlyph>,
    width: f32,
    ascent: f32,
    descent: f32,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct ShapeKey {
    text_hash: u64,
    px_tenths: u16,
    weight: u16,
}

fn hash_text_family(text: &str, family: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    family.hash(&mut h);
    0xffu8.hash(&mut h);
    text.hash(&mut h);
    h.finish()
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GlyphKey {
    font_idx: u16,
    glyph_id: GlyphId,
    px_tenths: u16,
    weight: u16,
    sub_x: u8,
    hint: bool,
}

struct RasterGlyph {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    is_color: bool,
    data: Vec<u8>,
}

const FONT_INTER_IDX: usize = 0;
const FONT_JAKARTA_IDX: usize = 1;
const MAX_LOADED_FONTS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CapsuleCacheKey {
    w_q: u16,
    h_q: u16,
    r_q: u16,
    preset_id: u8,
    alpha_q: u8,
    spec_q: u8,
    shadow_q: u8,
    is_studio: bool,
    art_id: u64,
    ambient_q: u8,
    scale_q: u16,
}

struct CachedCapsule {
    key: CapsuleCacheKey,
    pad_x: i32,
    pad_top: i32,
    pixmap: Pixmap,
}

pub struct NativeRenderer {
    phys_w: u32,
    phys_h: u32,
    pixmap: RefCell<Option<Pixmap>>,
    scale: f32,
    clip_stack: RefCell<Vec<ClipRect>>,
    clip_mask_cache: RefCell<Option<(ClipRect, Mask)>>,
    capsule_cache: Option<CachedCapsule>,
    prev_dirty: DirtyRect,
    cur_dirty: DirtyRect,
    full_dirty: bool,
    hint_text: bool,
    ink: Rgba,
    tone: Option<Rgba>,
    art_strength: f32,
    /// What is drawn around text (the "Text shadow" setting).
    pub text_edge: TextEdge,

    fonts: Vec<FontEntry>,
    family_map: HashMap<String, Option<usize>>,
    fallback_paths: HashMap<String, Option<usize>>,
    missing_char_failed: HashMap<u32, ()>,
    shape_ctx: ShapeContext,
    scale_ctx: ScaleContext,
    shape_cache: HashMap<ShapeKey, ShapedRun>,
    glyph_cache: HashMap<GlyphKey, Option<RasterGlyph>>,
    positioned_scratch: Vec<(GlyphKey, i32, i32)>,
}

impl NativeRenderer {
    pub fn new(phys_w: u32, phys_h: u32, dpi: f32) -> Result<Self, String> {
        let w = phys_w.max(1);
        let h = phys_h.max(1);
        let pixmap = Pixmap::new(w, h).ok_or_else(|| "Failed to allocate pixmap".to_string())?;
        let inter = FontEntry::from_bytes(FontData::Static(FONT_INTER), 0)
            .ok_or_else(|| "Failed to parse embedded Inter.ttf".to_string())?;
        let jakarta = FontEntry::from_bytes(FontData::Static(FONT_JAKARTA), 0)
            .ok_or_else(|| "Failed to parse embedded PlusJakartaSans.ttf".to_string())?;

        Ok(Self {
            phys_w: w,
            phys_h: h,
            pixmap: RefCell::new(Some(pixmap)),
            scale: (dpi / 96.0).max(0.5),
            clip_stack: RefCell::new(Vec::with_capacity(4)),
            clip_mask_cache: RefCell::new(None),
            capsule_cache: None,
            prev_dirty: DirtyRect { x: 0, y: 0, w, h },
            cur_dirty: DirtyRect { x: 0, y: 0, w, h },
            full_dirty: true,
            hint_text: true,
            ink: Rgba::new(1.0, 1.0, 1.0, 1.0),
            tone: None,
            art_strength: 1.0,
            text_edge: TextEdge::Shadow,
            fonts: vec![inter, jakarta],
            family_map: HashMap::with_capacity(8),
            fallback_paths: HashMap::with_capacity(8),
            missing_char_failed: HashMap::new(),
            shape_ctx: ShapeContext::new(),
            scale_ctx: ScaleContext::new(),
            shape_cache: HashMap::with_capacity(128),
            glyph_cache: HashMap::with_capacity(256),
            positioned_scratch: Vec::with_capacity(64),
        })
    }

    pub fn resize(&mut self, phys_w: u32, phys_h: u32, dpi: f32) {
        let w = phys_w.max(1);
        let h = phys_h.max(1);
        let scale_changed = ((dpi / 96.0).max(0.5) - self.scale).abs() > 0.001;
        self.scale = (dpi / 96.0).max(0.5);
        if self.phys_w != w || self.phys_h != h {
            self.phys_w = w;
            self.phys_h = h;
            *self.pixmap.borrow_mut() = Pixmap::new(w, h);
            self.clip_stack.borrow_mut().clear();
            *self.clip_mask_cache.borrow_mut() = None;
            self.prev_dirty = DirtyRect { x: 0, y: 0, w, h };
            self.cur_dirty = DirtyRect { x: 0, y: 0, w, h };
            self.full_dirty = true;
        }
        if scale_changed {
            self.shape_cache.clear();
            self.glyph_cache.clear();
            self.capsule_cache = None;
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.phys_w, self.phys_h)
    }

    pub fn take_present_dirty(&mut self) -> DirtyRect {
        let d = if self.full_dirty {
            self.full_dirty = false;
            DirtyRect {
                x: 0,
                y: 0,
                w: self.phys_w,
                h: self.phys_h,
            }
        } else {
            self.prev_dirty.union(self.cur_dirty)
        };
        self.prev_dirty = self.cur_dirty;
        d
    }

    /// Borrows the current premultiplied RGBA8888 pixmap slice directly (zero-copy/zero-swizzle for macOS CGImage).
    #[allow(dead_code)]
    pub fn with_rgba_premul<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let pm_opt = self.pixmap.borrow();
        let pm = pm_opt.as_ref()?;
        Some(f(pm.data()))
    }

    /// Swizzles premultiplied RGBA8888 -> BGRA8888 directly into `dst` (full-surface layout)
    /// for ONLY the pixels inside `rect`, avoiding any intermediate full-frame scratch buffer.
    #[allow(dead_code)]
    pub fn swizzle_rect_to_bgra(&self, dst: &mut [u8], rect: DirtyRect) {
        if rect.is_empty() {
            return;
        }
        let pm_opt = self.pixmap.borrow();
        let Some(pm) = pm_opt.as_ref() else {
            return;
        };
        let pw = self.phys_w as usize;
        let ph = self.phys_h as usize;
        let x0 = (rect.x as usize).min(pw);
        let y0 = (rect.y as usize).min(ph);
        let x1 = ((rect.x + rect.w) as usize).min(pw);
        let y1 = ((rect.y + rect.h) as usize).min(ph);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let src = pm.data();
        let row_bytes = pw * 4;
        let span_bytes = (x1 - x0) * 4;
        for y in y0..y1 {
            let off = y * row_bytes + x0 * 4;
            if off + span_bytes > dst.len() || off + span_bytes > src.len() {
                break;
            }
            swizzle_rgba_to_bgra_slice(&src[off..off + span_bytes], &mut dst[off..off + span_bytes]);
        }
    }

    /// Swizzles a cropped dirty rectangle into a compact tightly-packed BGRA8888 buffer (X11).
    #[allow(dead_code)]
    pub fn swizzle_rect_compact_to_bgra(&self, rect: DirtyRect, out: &mut Vec<u8>) -> (u32, u32) {
        let pm_opt = self.pixmap.borrow();
        let Some(pm) = pm_opt.as_ref() else {
            out.clear();
            return (0, 0);
        };
        let pw = self.phys_w as usize;
        let ph = self.phys_h as usize;
        let x0 = (rect.x as usize).min(pw);
        let y0 = (rect.y as usize).min(ph);
        let x1 = ((rect.x + rect.w) as usize).min(pw);
        let y1 = ((rect.y + rect.h) as usize).min(ph);
        if x0 >= x1 || y0 >= y1 {
            out.clear();
            return (0, 0);
        }
        let rw = x1 - x0;
        let rh = y1 - y0;
        let span_bytes = rw * 4;
        out.resize(rw * rh * 4, 0);
        let src = pm.data();
        let row_bytes = pw * 4;
        for row in 0..rh {
            let s_off = (y0 + row) * row_bytes + x0 * 4;
            let d_off = row * span_bytes;
            swizzle_rgba_to_bgra_slice(&src[s_off..s_off + span_bytes], &mut out[d_off..d_off + span_bytes]);
        }
        (rw as u32, rh as u32)
    }

    /// Swizzles a contiguous strip of rows `[y0..y0+rows)` into a caller-supplied compact buffer.
    #[allow(dead_code)]
    pub fn swizzle_rows_to_bgra(&self, y0: u32, rows: u32, out: &mut Vec<u8>) {
        let pm_opt = self.pixmap.borrow();
        let Some(pm) = pm_opt.as_ref() else {
            out.clear();
            return;
        };
        let pw = self.phys_w as usize;
        let y_start = (y0 as usize).min(self.phys_h as usize);
        let y_end = ((y0 + rows) as usize).min(self.phys_h as usize);
        let len = (y_end - y_start) * pw * 4;
        out.resize(len, 0);
        let src = &pm.data()[y_start * pw * 4..y_end * pw * 4];
        swizzle_rgba_to_bgra_slice(src, out);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_backdrop(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _r: f32,
        _preset: &str,
        _opacity: f32,
    ) {
    }

    pub fn trim_transient_caches(&mut self) {
        if self.shape_cache.len() > 256 {
            self.shape_cache.clear();
        }
        if self.glyph_cache.len() > 512 {
            self.glyph_cache.clear();
        }
    }

    pub fn trim_gpu_memory(&mut self) {
        self.shape_cache.clear();
        self.shape_cache.shrink_to_fit();
        self.glyph_cache.clear();
        self.glyph_cache.shrink_to_fit();
        self.positioned_scratch.clear();
        self.positioned_scratch.shrink_to_fit();
        *self.clip_mask_cache.borrow_mut() = None;
        self.capsule_cache = None;
        *self.pixmap.borrow_mut() = None;
        self.full_dirty = true;
    }

    fn ensure_pixmap(&self) {
        let mut pm = self.pixmap.borrow_mut();
        if pm.is_none() {
            *pm = Pixmap::new(self.phys_w, self.phys_h);
        }
    }

    /// Colour of every white text and icon, the user's choice (set before each frame).
    pub fn set_ink(&mut self, c: Rgba) {
        self.ink = c;
    }

    /// Glass colour of a coloured preset (`None` = the plain one's tint) and how strongly the album
    /// art colours the glass (1.0 = normal), set before each frame.
    pub fn set_tone(&mut self, tone: Option<Rgba>, art_strength: f32) {
        self.art_strength = art_strength;
        if self.tone != tone {
            self.tone = tone;
            self.capsule_cache = None;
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

    pub fn begin_frame(&mut self, sharpness: &str) {
        self.hint_text = sharpness != "smooth";
        self.text_edge = match sharpness {
            "smooth" => TextEdge::None,
            "glow" => TextEdge::Glow,
            _ => TextEdge::Shadow,
        };
        self.clip_stack.borrow_mut().clear();

        let mut pm_opt = self.pixmap.borrow_mut();
        if pm_opt.is_none() {
            *pm_opt = Pixmap::new(self.phys_w, self.phys_h);
            self.full_dirty = true;
            return;
        }
        let Some(pm) = pm_opt.as_mut() else {
            return;
        };
        if self.full_dirty || self.prev_dirty.is_empty() {
            pm.data_mut().fill(0);
        } else {
            let pw = self.phys_w as usize;
            let ph = self.phys_h as usize;
            let x0 = (self.prev_dirty.x as usize).min(pw);
            let y0 = (self.prev_dirty.y as usize).min(ph);
            let x1 = ((self.prev_dirty.x + self.prev_dirty.w) as usize).min(pw);
            let y1 = ((self.prev_dirty.y + self.prev_dirty.h) as usize).min(ph);
            let data = pm.data_mut();
            let row_bytes = pw * 4;
            let span_bytes = (x1 - x0) * 4;
            if span_bytes == row_bytes {
                data[y0 * row_bytes..y1 * row_bytes].fill(0);
            } else {
                for y in y0..y1 {
                    let off = y * row_bytes + x0 * 4;
                    data[off..off + span_bytes].fill(0);
                }
            }
        }
        self.cur_dirty = DirtyRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }

    pub fn end_frame_dirty(
        &mut self,
        _vsync: bool,
        dip_x: f32,
        dip_y: f32,
        dip_w: f32,
        dip_h: f32,
    ) {
        let pad_x = 14.0;
        let pad_top = 10.0;
        let pad_bot = 20.0;
        let x0 = (((dip_x - pad_x) * self.scale).floor().max(0.0) as u32).min(self.phys_w);
        let y0 = (((dip_y - pad_top) * self.scale).floor().max(0.0) as u32).min(self.phys_h);
        let x1 = (((dip_x + dip_w + pad_x) * self.scale).ceil().max(0.0) as u32).min(self.phys_w);
        let y1 = (((dip_y + dip_h + pad_bot) * self.scale).ceil().max(0.0) as u32).min(self.phys_h);
        self.cur_dirty = DirtyRect {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        };
    }

    fn transform(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    fn active_clip_rect(&self) -> Option<ClipRect> {
        self.clip_stack.borrow().last().copied()
    }

    fn with_clip_mask<F>(&self, bx0: f32, by0: f32, bx1: f32, by1: f32, f: F)
    where
        F: FnOnce(Option<&Mask>),
    {
        let Some(cr) = self.active_clip_rect() else {
            f(None);
            return;
        };
        if bx1 <= cr.x0 as f32
            || bx0 >= cr.x1 as f32
            || by1 <= cr.y0 as f32
            || by0 >= cr.y1 as f32
        {
            return;
        }
        if cr.contains_box(bx0, by0, bx1, by1) {
            f(None);
            return;
        }
        let mut cache = self.clip_mask_cache.borrow_mut();
        let needs_rebuild = match cache.as_ref() {
            Some((cached_rect, _)) => *cached_rect != cr,
            None => true,
        };
        if needs_rebuild {
            let mut mask = match cache.take() {
                Some((_, mut m)) if m.width() == self.phys_w && m.height() == self.phys_h => {
                    m.clear();
                    m
                }
                _ => match Mask::new(self.phys_w, self.phys_h) {
                    Some(m) => m,
                    None => {
                        f(None);
                        return;
                    }
                },
            };
            let mw = self.phys_w as usize;
            let x0 = cr.x0.clamp(0, self.phys_w as i32) as usize;
            let x1 = cr.x1.clamp(0, self.phys_w as i32) as usize;
            let y0 = cr.y0.clamp(0, self.phys_h as i32) as usize;
            let y1 = cr.y1.clamp(0, self.phys_h as i32) as usize;
            if x0 < x1 && y0 < y1 {
                let data = mask.data_mut();
                for y in y0..y1 {
                    let row = y * mw;
                    data[row + x0..row + x1].fill(255);
                }
            }
            *cache = Some((cr, mask));
        }
        f(cache.as_ref().map(|(_, m)| m));
    }

    fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        if rad <= 0.01 {
            return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
        }
        let k = rad * 0.5522848;
        let mut pb = PathBuilder::new();
        pb.move_to(x + rad, y);
        pb.line_to(x + w - rad, y);
        pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
        pb.line_to(x + w, y + h - rad);
        pb.cubic_to(
            x + w,
            y + h - rad + k,
            x + w - rad + k,
            y + h,
            x + w - rad,
            y + h,
        );
        pb.line_to(x + rad, y + h);
        pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
        pb.line_to(x, y + rad);
        pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
        pb.close();
        pb.finish()
    }

    /// API parity with the Windows renderer: icons go without the glow here.
    pub fn draw_with_glow(&self, _col: Rgba, draw: impl Fn(&Self)) {
        draw(self);
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rect_gradient(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        end: (f32, f32),
        stops: Vec<GradientStop>,
    ) {
        let Some(path) = Self::rounded_rect_path(x, y, w, h, r) else {
            return;
        };
        let (from, to) = (Point::from_xy(x, y), Point::from_xy(end.0, end.1));
        let Some(shader) = LinearGradient::new(from, to, stops, SpreadMode::Pad, Transform::identity()) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        self.with_clip_mask(x * s - 1.0, y * s - 1.0, (x + w) * s + 1.0, (y + h) * s + 1.0, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
            }
        });
    }

    /// A strip with every hue from left to right, at this saturation and full brightness.
    pub fn draw_hue_strip(&mut self, x: f32, y: f32, w: f32, h: f32, sat: f32) {
        let pure = [(1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 0, 0)];
        let at = |c: i32| 1.0 - sat * (1 - c) as f32;
        let stops = pure
            .iter()
            .enumerate()
            .map(|(i, &(r, g, b))| GradientStop::new(i as f32 / 6.0, Rgba::new(at(r), at(g), at(b), 1.0).to_skia()))
            .collect();
        self.fill_rect_gradient(x, y, w, h, h * 0.5, (x + w, y), stops);
    }

    /// Every shade of one hue: white to the pure colour from left to right, black at the bottom.
    pub fn draw_shade_plane(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, hue: Rgba) {
        let (white, black) = (Rgba::new(1.0, 1.0, 1.0, 1.0), Rgba::new(0.0, 0.0, 0.0, 1.0));
        let veil = |from: Rgba, to: Rgba| vec![GradientStop::new(0.0, from.to_skia()), GradientStop::new(1.0, to.to_skia())];
        self.fill_rounded_rect(x, y, w, h, r, hue);
        self.fill_rect_gradient(x, y, w, h, r, (x + w, y), veil(white, white.with_alpha(0.0)));
        self.fill_rect_gradient(x, y, w, h, r, (x, y + h), veil(black.with_alpha(0.0), black));
    }

    pub fn fill_rounded_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgba) {
        if color.a <= 0.001 {
            return;
        }
        let Some(path) = Self::rounded_rect_path(x, y, w, h, r) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        self.with_clip_mask(x * s - 1.0, y * s - 1.0, (x + w) * s + 1.0, (y + h) * s + 1.0, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        stroke_w: f32,
        color: Rgba,
    ) {
        if color.a <= 0.001 || stroke_w <= 0.0 {
            return;
        }
        let Some(path) = Self::rounded_rect_path(x, y, w, h, r) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let stroke = Stroke {
            width: stroke_w,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        let pad = stroke_w * s + 1.5;
        self.ensure_pixmap();
        self.with_clip_mask(x * s - pad, y * s - pad, (x + w) * s + pad, (y + h) * s + pad, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.stroke_path(&path, &paint, &stroke, tf, mask);
            }
        });
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if r <= 0.0 || color.a <= 0.001 {
            return;
        }
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        self.with_clip_mask(
            (cx - r) * s - 1.0,
            (cy - r) * s - 1.0,
            (cx + r) * s + 1.0,
            (cy + r) * s + 1.0,
            |mask| {
                if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                    pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
                }
            },
        );
    }

    pub fn draw_circle(&self, cx: f32, cy: f32, r: f32, stroke_w: f32, color: Rgba) {
        if r <= 0.0 || color.a <= 0.001 {
            return;
        }
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let stroke = Stroke {
            width: stroke_w,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        let pad = stroke_w * s + 1.5;
        self.ensure_pixmap();
        self.with_clip_mask(
            (cx - r) * s - pad,
            (cy - r) * s - pad,
            (cx + r) * s + pad,
            (cy + r) * s + pad,
            |mask| {
                if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                    pm.stroke_path(&path, &paint, &stroke, tf, mask);
                }
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke_w: f32,
        color: Rgba,
    ) {
        if color.a <= 0.001 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let stroke = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        let pad = stroke_w * s + 1.5;
        self.ensure_pixmap();
        self.with_clip_mask(
            x1.min(x2) * s - pad,
            y1.min(y2) * s - pad,
            x1.max(x2) * s + pad,
            y1.max(y2) * s + pad,
            |mask| {
                if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                    pm.stroke_path(&path, &paint, &stroke, tf, mask);
                }
            },
        );
    }

    pub fn draw_polyline(&self, pts: &[(f32, f32)], stroke_w: f32, color: Rgba) {
        if pts.len() < 2 || color.a <= 0.001 {
            return;
        }
        let mut pb = PathBuilder::new();
        let (x0, y0) = pts[0];
        let mut min_x = x0;
        let mut max_x = x0;
        let mut min_y = y0;
        let mut max_y = y0;
        pb.move_to(x0, y0);
        for &(x, y) in &pts[1..] {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            pb.line_to(x, y);
        }
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let stroke = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        let pad = stroke_w * s + 1.5;
        self.ensure_pixmap();
        self.with_clip_mask(
            min_x * s - pad,
            min_y * s - pad,
            max_x * s + pad,
            max_y * s + pad,
            |mask| {
                if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                    pm.stroke_path(&path, &paint, &stroke, tf, mask);
                }
            },
        );
    }

    /// Fills a closed polygon (one anti-aliased path, so no seams between parts).
    /// Fills a rounded rect (x, y, w, h, radius), as a ring when `inner` is given. The gap along
    /// `hole` is painted dark here instead of being cut out.
    pub fn fill_rounded_rect_cut(
        &self,
        outer: (f32, f32, f32, f32, f32),
        inner: Option<(f32, f32, f32, f32, f32)>,
        hole: &[(f32, f32)],
        hole_w: f32,
        color: Rgba,
    ) {
        let (x, y, w, h, rad) = outer;
        match inner {
            Some(i) => {
                let line = i.0 - x;
                let half = line * 0.5;
                self.draw_rounded_rect(x + half, y + half, w - line, h - line, rad - half, line, color);
            }
            None => self.fill_rounded_rect(x, y, w, h, rad, color),
        }
        if let Some(&first) = hole.first() {
            let mut edge = hole.to_vec();
            edge.push(first);
            self.draw_polyline(&edge, hole_w, Rgba::new(0.06, 0.07, 0.09, 0.6));
        }
    }

    pub fn fill_polygon(&self, pts: &[(f32, f32)], color: Rgba) {
        if pts.len() < 3 || color.a <= 0.001 {
            return;
        }
        let mut pb = PathBuilder::new();
        let (mut x0, mut y0, mut x1, mut y1) = (pts[0].0, pts[0].1, pts[0].0, pts[0].1);
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            pb.line_to(x, y);
        }
        pb.close();
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        self.with_clip_mask(x0 * s - 1.0, y0 * s - 1.0, x1 * s + 1.0, y1 * s + 1.0, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
            }
        });
    }

    pub fn fill_triangle(&self, p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), color: Rgba) {
        if color.a <= 0.001 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(p1.0, p1.1);
        pb.line_to(p2.0, p2.1);
        pb.line_to(p3.0, p3.1);
        pb.close();
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_skia());
        let tf = self.transform();
        let s = self.scale;
        let bx0 = p1.0.min(p2.0).min(p3.0) * s - 1.0;
        let by0 = p1.1.min(p2.1).min(p3.1) * s - 1.0;
        let bx1 = p1.0.max(p2.0).max(p3.0) * s + 1.0;
        let by1 = p1.1.max(p2.1).max(p3.1) * s + 1.0;
        self.ensure_pixmap();
        self.with_clip_mask(bx0, by0, bx1, by1, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
            }
        });
    }

    pub fn push_rect_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        let cr = ClipRect {
            x0: (x * self.scale).floor().clamp(0.0, self.phys_w as f32) as i32,
            y0: (y * self.scale).floor().clamp(0.0, self.phys_h as f32) as i32,
            x1: ((x + w.max(0.0)) * self.scale)
                .ceil()
                .clamp(0.0, self.phys_w as f32) as i32,
            y1: ((y + h.max(0.0)) * self.scale)
                .ceil()
                .clamp(0.0, self.phys_h as f32) as i32,
        };
        let mut stack = self.clip_stack.borrow_mut();
        let next = match stack.last().copied() {
            Some(prev) => prev.intersect(cr),
            None => cr,
        };
        stack.push(next);
    }

    pub fn pop_rect_clip(&self) {
        self.clip_stack.borrow_mut().pop();
    }

    /// Top Bar mode is Windows-only; kept for API parity with the Windows renderer.
    pub fn push_opacity_layer(&self, _opacity: f32) {}

    pub fn pop_layer(&self) {}

    pub fn draw_bar(&mut self, _ambient_art: Option<&DecodedArt>, _ambient_opacity: f32) {}

    pub fn push_bar_clip(&mut self) -> bool {
        false
    }

    pub fn push_frame_clip(&mut self) -> bool {
        false
    }

    pub fn sync_panel_backdrop(&mut self, _panels: [Option<((f32, f32, f32, f32, f32), f32)>; 2]) {}

    pub fn draw_bar_block(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _ambient_art: Option<&DecodedArt>,
        _ambient_opacity: f32,
    ) {
    }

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
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let s = self.scale;
        let ambient_opacity = ambient_opacity * self.art_strength;
        self.ensure_pixmap();

        let preset_id = match preset {
            "crystal" => 1,
            "frosted" => 2,
            "smoked" | "navy" | "pink" | "silver" | "custom" => 3,
            _ => 0,
        };
        let key = CapsuleCacheKey {
            w_q: (w * 4.0).round().clamp(0.0, 65535.0) as u16,
            h_q: (h * 4.0).round().clamp(0.0, 65535.0) as u16,
            r_q: (rad * 4.0).round().clamp(0.0, 65535.0) as u16,
            preset_id,
            alpha_q: (glass_alpha.clamp(0.0, 1.0) * 200.0).round() as u8,
            spec_q: (specular.clamp(0.0, 1.0) * 200.0).round() as u8,
            shadow_q: (shadow_intensity.clamp(0.0, 1.0) * 200.0).round() as u8,
            is_studio,
            art_id: ambient_art.map(|a| a.id).unwrap_or(0),
            ambient_q: (ambient_opacity.clamp(0.0, 1.0) * 200.0).round() as u8,
            scale_q: (s * 120.0).round().clamp(1.0, 65535.0) as u16,
        };

        let hit = self
            .capsule_cache
            .as_ref()
            .map(|c| c.key == key)
            .unwrap_or(false);
        if !hit {
            let pad_x_dip = 12.0f32;
            let pad_top_dip = 8.0f32;
            let pad_bot_dip = 18.0f32;
            let cw = ((w + pad_x_dip * 2.0) * s).ceil().max(1.0) as u32;
            let ch = ((h + pad_top_dip + pad_bot_dip) * s).ceil().max(1.0) as u32;
            if let Some(mut cpm) = Pixmap::new(cw, ch) {
                let tf = Transform::from_scale(s, s);
                let lx = pad_x_dip;
                let ly = pad_top_dip;

                let sh = shadow_intensity.clamp(0.0, 1.0);
                if sh > 0.005 {
                    for i in 0..3 {
                        let t = (i as f32 + 0.5) / 3.0;
                        let inv = 1.0 - t;
                        let spread_x = inv * 9.0;
                        let spread_top = inv * 5.0;
                        let spread_bot = inv * 10.5;
                        let y_off = inv * 5.8 + 1.0;
                        let layer_a = sh * (0.036 + 0.165 * t * t);
                        if let Some(sp) = Self::rounded_rect_path(
                            lx - spread_x,
                            ly - spread_top + y_off,
                            w + spread_x * 2.0,
                            h + spread_top + spread_bot,
                            rad + spread_x * 0.75,
                        ) {
                            let mut paint = Paint {
                                anti_alias: true,
                                ..Default::default()
                            };
                            paint.set_color(Rgba::new(0.0, 0.0, 0.0, layer_a).to_skia());
                            cpm.fill_path(&sp, &paint, FillRule::Winding, tf, None);
                        }
                    }
                }

                if let Some(body_path) = Self::rounded_rect_path(lx, ly, w, h, rad) {
                    let a_base = if is_studio {
                        (glass_alpha + 0.34).clamp(0.68, 0.94)
                    } else {
                        match preset {
                            "crystal" => (glass_alpha + 0.16).clamp(0.45, 0.85),
                            "frosted" => (glass_alpha + 0.24).clamp(0.58, 0.92),
                            "smoked" | "navy" | "pink" | "silver" | "custom" => (glass_alpha + 0.30).clamp(0.64, 0.94),
                            _ => (glass_alpha + 0.20).clamp(0.54, 0.90),
                        }
                    };
                    let tint = ambient_art
                        .map(|a| a.tint)
                        .unwrap_or(Rgba::new(0.18, 0.24, 0.32, 1.0));
                    let t_mix = if ambient_art.is_some() && ambient_opacity > 0.02 {
                        (0.28 * ambient_opacity).clamp(0.0, 0.38)
                    } else {
                        0.0
                    };
                    let top_c = Rgba::new(
                        0.09 * (1.0 - t_mix) + tint.r * t_mix,
                        0.10 * (1.0 - t_mix) + tint.g * t_mix,
                        0.13 * (1.0 - t_mix) + tint.b * t_mix,
                        a_base,
                    );
                    let bot_c = Rgba::new(
                        0.04 * (1.0 - t_mix) + tint.r * t_mix * 0.65,
                        0.05 * (1.0 - t_mix) + tint.g * t_mix * 0.65,
                        0.07 * (1.0 - t_mix) + tint.b * t_mix * 0.65,
                        (a_base + 0.06).min(0.96),
                    );
                    let (top_c, bot_c) = match self.tone {
                        Some(t) => (
                            t.with_alpha(top_c.a),
                            Rgba::new(t.r * 0.74, t.g * 0.74, t.b * 0.74, bot_c.a),
                        ),
                        None => (top_c, bot_c),
                    };
                    if let Some(grad) = LinearGradient::new(
                        Point::from_xy(lx, ly),
                        Point::from_xy(lx, ly + h),
                        vec![
                            GradientStop::new(0.0, top_c.to_skia()),
                            GradientStop::new(1.0, bot_c.to_skia()),
                        ],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) {
                        let paint = Paint {
                            shader: grad,
                            anti_alias: true,
                            ..Default::default()
                        };
                        cpm.fill_path(&body_path, &paint, FillRule::Winding, tf, None);
                    }

                    if let Some(art) = ambient_art {
                        if ambient_opacity > 0.02 {
                            let bp = &art.backdrop_pixmap;
                            let sx = w / bp.width().max(1) as f32;
                            let sy = h / bp.height().max(1) as f32;
                            let cover_s = sx.max(sy);
                            let draw_w = bp.width() as f32 * cover_s;
                            let draw_h = bp.height() as f32 * cover_s;
                            let ox = lx + (w - draw_w) * 0.5;
                            let oy = ly + (h - draw_h) * 0.5;
                            let pat = Pattern::new(
                                bp.as_ref(),
                                SpreadMode::Pad,
                                FilterQuality::Bilinear,
                                (0.28 * ambient_opacity).clamp(0.0, 0.36),
                                Transform::from_scale(cover_s, cover_s).post_translate(ox, oy),
                            );
                            let paint = Paint {
                                shader: pat,
                                anti_alias: true,
                                ..Default::default()
                            };
                            cpm.fill_path(&body_path, &paint, FillRule::Winding, tf, None);
                        }
                    }

                    let spec = specular.clamp(0.0, 1.0);
                    if spec > 0.01 {
                        if let Some(sheen) = LinearGradient::new(
                            Point::from_xy(lx, ly),
                            Point::from_xy(lx, ly + (h * 0.42).max(16.0)),
                            vec![
                                GradientStop::new(
                                    0.0,
                                    Rgba::new(1.0, 1.0, 1.0, 0.16 * spec).to_skia(),
                                ),
                                GradientStop::new(
                                    0.55,
                                    Rgba::new(1.0, 1.0, 1.0, 0.03 * spec).to_skia(),
                                ),
                                GradientStop::new(1.0, Rgba::new(1.0, 1.0, 1.0, 0.0).to_skia()),
                            ],
                            SpreadMode::Pad,
                            Transform::identity(),
                        ) {
                            let paint = Paint {
                                shader: sheen,
                                anti_alias: true,
                                ..Default::default()
                            };
                            cpm.fill_path(&body_path, &paint, FillRule::Winding, tf, None);
                        }
                        if let Some(caustic) = RadialGradient::new(
                            Point::from_xy(lx + w * 0.5, ly + h * 0.96),
                            Point::from_xy(lx + w * 0.5, ly + h * 0.96),
                            (w * 0.46).max(20.0),
                            vec![
                                GradientStop::new(
                                    0.0,
                                    Rgba::new(
                                        0.55 + tint.r * 0.45,
                                        0.60 + tint.g * 0.40,
                                        0.68 + tint.b * 0.32,
                                        0.16 * spec,
                                    )
                                    .to_skia(),
                                ),
                                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 0.0, 0.0).to_skia()),
                            ],
                            SpreadMode::Pad,
                            Transform::identity(),
                        ) {
                            let paint = Paint {
                                shader: caustic,
                                anti_alias: true,
                                ..Default::default()
                            };
                            cpm.fill_path(&body_path, &paint, FillRule::Winding, tf, None);
                        }
                        if let Some(rim_path) = Self::rounded_rect_path(
                            lx + 0.5,
                            ly + 0.5,
                            (w - 1.0).max(1.0),
                            (h - 1.0).max(1.0),
                            (rad - 0.5).max(0.0),
                        ) {
                            if let Some(rim_grad) = LinearGradient::new(
                                Point::from_xy(lx, ly),
                                Point::from_xy(lx + w * 0.35, ly + h),
                                vec![
                                    GradientStop::new(
                                        0.0,
                                        Rgba::new(1.0, 1.0, 1.0, 0.36 * spec).to_skia(),
                                    ),
                                    GradientStop::new(
                                        0.45,
                                        Rgba::new(1.0, 1.0, 1.0, 0.10 * spec).to_skia(),
                                    ),
                                    GradientStop::new(
                                        1.0,
                                        Rgba::new(1.0, 1.0, 1.0, 0.22 * spec).to_skia(),
                                    ),
                                ],
                                SpreadMode::Pad,
                                Transform::identity(),
                            ) {
                                let paint = Paint {
                                    shader: rim_grad,
                                    anti_alias: true,
                                    ..Default::default()
                                };
                                let stroke = Stroke {
                                    width: 1.05,
                                    ..Default::default()
                                };
                                cpm.stroke_path(&rim_path, &paint, &stroke, tf, None);
                            }
                        }
                    }
                }
                self.capsule_cache = Some(CachedCapsule {
                    key,
                    pad_x: (pad_x_dip * s).round() as i32,
                    pad_top: (pad_top_dip * s).round() as i32,
                    pixmap: cpm,
                });
            }
        }

        if let Some(ref cached) = self.capsule_cache {
            let dst_x = (x * s).round() as i32 - cached.pad_x;
            let dst_y = (y * s).round() as i32 - cached.pad_top;
            let sw = cached.pixmap.width() as i32;
            let sh = cached.pixmap.height() as i32;
            let active_clip = self.active_clip_rect();
            let clip = active_clip.unwrap_or(ClipRect {
                x0: 0,
                y0: 0,
                x1: self.phys_w as i32,
                y1: self.phys_h as i32,
            });
            let x0 = dst_x.max(clip.x0).max(0);
            let y0 = dst_y.max(clip.y0).max(0);
            let x1 = (dst_x + sw).min(clip.x1).min(self.phys_w as i32);
            let y1 = (dst_y + sh).min(clip.y1).min(self.phys_h as i32);
            if x0 < x1 && y0 < y1 {
                if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                    let dst_w = self.phys_w as usize;
                    let src_w = sw as usize;
                    let src_data = cached.pixmap.data();
                    let dst_data = pm.data_mut();
                    let copy_bytes = ((x1 - x0) as usize) * 4;
                    let src_x0 = (x0 - dst_x) as usize;
                    for py in y0..y1 {
                        let sy = (py - dst_y) as usize;
                        let s_off = (sy * src_w + src_x0) * 4;
                        let d_off = ((py as usize) * dst_w + (x0 as usize)) * 4;
                        dst_data[d_off..d_off + copy_bytes]
                            .copy_from_slice(&src_data[s_off..s_off + copy_bytes]);
                    }
                }
            }
        }
    }

    pub fn draw_art_cover(
        &self,
        art: &DecodedArt,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
    ) {
        let Some(path) = Self::rounded_rect_path(x, y, w, h, r) else {
            return;
        };
        let src = &art.art_pixmap;
        let sx = w / src.width().max(1) as f32;
        let sy = h / src.height().max(1) as f32;
        let cover_s = sx.max(sy);
        let draw_w = src.width() as f32 * cover_s;
        let draw_h = src.height() as f32 * cover_s;
        let ox = x + (w - draw_w) * 0.5;
        let oy = y + (h - draw_h) * 0.5;
        let pat = Pattern::new(
            src.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            1.0,
            Transform::from_scale(cover_s, cover_s).post_translate(ox, oy),
        );
        let paint = Paint {
            shader: pat,
            anti_alias: true,
            ..Default::default()
        };
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        self.with_clip_mask(x * s - 1.0, y * s - 1.0, (x + w) * s + 1.0, (y + h) * s + 1.0, |mask| {
            if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
            }
        });
    }

    pub fn decode_icon(&mut self, bytes: &[u8]) -> Option<DecodedArt> {
        self.decode_art(bytes)
    }

    pub fn decode_art(&mut self, bytes: &[u8]) -> Option<DecodedArt> {
        let img = image::load_from_memory(bytes).ok()?;
        let rgba = img.to_rgba8();
        let (orig_w, orig_h) = rgba.dimensions();
        if orig_w == 0 || orig_h == 0 {
            return None;
        }
        let corner_alpha = [
            rgba.get_pixel(0, 0)[3],
            rgba.get_pixel(orig_w - 1, 0)[3],
            rgba.get_pixel(0, orig_h - 1)[3],
            rgba.get_pixel(orig_w - 1, orig_h - 1)[3],
        ];
        let is_placeholder_icon = orig_w == orig_h && corner_alpha.iter().all(|&a| a < 30);

        let side = orig_w.min(orig_h);
        let target = side.min(160);
        let resized = if orig_w != orig_h {
            let cx = (orig_w - side) / 2;
            let cy = (orig_h - side) / 2;
            let cropped = image::imageops::crop_imm(&rgba, cx, cy, side, side);
            image::imageops::resize(&cropped.to_image(), target, target, image::imageops::FilterType::Triangle)
        } else {
            image::imageops::resize(&rgba, target, target, image::imageops::FilterType::Triangle)
        };
        let art_pixmap = rgba_image_to_pixmap(&resized)?;

        let tiny = image::imageops::resize(
            &resized,
            40,
            40,
            image::imageops::FilterType::Triangle,
        );
        let tint = extract_dominant_tint(&tiny);
        let luma = {
            let n = (tiny.width() * tiny.height()).max(1) as f32;
            tiny.pixels()
                .map(|p| {
                    (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0
                })
                .sum::<f32>()
                / n
        };
        let blurred = image::imageops::blur(&tiny, 2.2);
        let backdrop_pixmap = rgba_image_to_pixmap(&blurred)?;

        Some(DecodedArt {
            id: NEXT_ART_ID.fetch_add(1, Ordering::Relaxed),
            art_pixmap,
            backdrop_pixmap,
            tint,
            luma,
            is_placeholder_icon,
        })
    }

    fn load_font_file(&mut self, path: &str) -> Option<usize> {
        if let Some(&cached) = self.fallback_paths.get(path) {
            return cached;
        }
        if self.fonts.len() >= MAX_LOADED_FONTS {
            return None;
        }
        let mmap = MmapFont::open(path)?;
        let entry = FontEntry::from_bytes(FontData::Mmap(mmap), 0)?;
        let idx = self.fonts.len();
        self.fonts.push(entry);
        self.fallback_paths.insert(path.to_string(), Some(idx));
        Some(idx)
    }

    fn resolve_primary_font(&mut self, family: &str) -> usize {
        let trimmed = family.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("Inter")
            || trimmed.eq_ignore_ascii_case("Segoe UI Variable Text")
        {
            return FONT_INTER_IDX;
        }
        if trimmed.eq_ignore_ascii_case("Plus Jakarta Sans") {
            return FONT_JAKARTA_IDX;
        }
        let key = trimmed.to_ascii_lowercase();
        if let Some(&cached) = self.family_map.get(&key) {
            return cached.unwrap_or(FONT_INTER_IDX);
        }
        let loaded = if self.fonts.len() < MAX_LOADED_FONTS {
            system_font_for_family(trimmed).and_then(|p| self.load_font_file(&p))
        } else {
            None
        };
        self.family_map.insert(key, loaded);
        loaded.unwrap_or(FONT_INTER_IDX)
    }

    fn resolve_font_for_char(&mut self, ch: char, primary: usize) -> usize {
        if self.fonts[primary].as_ref().charmap().map(ch) != 0 {
            return primary;
        }
        let alt = if primary == FONT_INTER_IDX {
            FONT_JAKARTA_IDX
        } else {
            FONT_INTER_IDX
        };
        if self.fonts[alt].as_ref().charmap().map(ch) != 0 {
            return alt;
        }
        for (i, font) in self.fonts.iter().enumerate().skip(2) {
            if font.as_ref().charmap().map(ch) != 0 {
                return i;
            }
        }
        let cp = ch as u32;
        if cp < 0x20
            || self.fonts.len() >= MAX_LOADED_FONTS
            || self.missing_char_failed.contains_key(&cp)
        {
            return primary;
        }
        for path in system_fallback_paths_for_char(cp) {
            if let Some(idx) = self.load_font_file(&path) {
                if self.fonts[idx].as_ref().charmap().map(ch) != 0 {
                    return idx;
                }
            }
        }
        if self.missing_char_failed.len() < 512 {
            self.missing_char_failed.insert(cp, ());
        }
        primary
    }

    fn ensure_shaped_run(
        &mut self,
        text: &str,
        family: &str,
        px_size: f32,
        weight: u16,
    ) -> ShapeKey {
        let px_tenths = (px_size * 10.0).round().clamp(40.0, 4000.0) as u16;
        let w = weight.clamp(100, 900);
        let key = ShapeKey {
            text_hash: hash_text_family(text, family),
            px_tenths,
            weight: w,
        };
        if let Some(existing) = self.shape_cache.get(&key) {
            if existing.text == text && existing.family == family {
                return key;
            }
        }

        let primary = self.resolve_primary_font(family);
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        let mut cur_font: Option<usize> = None;
        let mut run_start = 0usize;
        for (byte_idx, ch) in text.char_indices() {
            let fidx = if ch.is_whitespace() {
                cur_font.unwrap_or(primary)
            } else {
                self.resolve_font_for_char(ch, primary)
            };
            match cur_font {
                Some(cf) if cf == fidx => {}
                Some(cf) => {
                    runs.push((cf, run_start, byte_idx));
                    cur_font = Some(fidx);
                    run_start = byte_idx;
                }
                None => {
                    cur_font = Some(fidx);
                    run_start = byte_idx;
                }
            }
        }
        if let Some(cf) = cur_font {
            runs.push((cf, run_start, text.len()));
        }

        let primary_metrics = {
            let f = self.fonts[primary].as_ref();
            let m = f.metrics(&[]);
            m.scale(px_size)
        };
        let mut glyphs = Vec::with_capacity(text.len());
        let mut pen_x = 0.0f32;
        for (fidx, start, end) in runs {
            let slice = &text[start..end];
            let entry = &self.fonts[fidx];
            let font_ref = entry.as_ref();
            let mut builder = self.shape_ctx.builder(font_ref).size(px_size);
            if entry.has_wght {
                builder = builder.variations(&[("wght", w as f32)]);
            }
            let mut shaper = builder.build();
            shaper.add_str(slice);
            shaper.shape_with(|cluster| {
                for g in cluster.glyphs {
                    glyphs.push(ShapedGlyph {
                        font_idx: fidx as u16,
                        glyph_id: g.id,
                        x: pen_x + g.x,
                        y: -g.y,
                    });
                    pen_x += g.advance;
                }
            });
        }

        if self.shape_cache.len() > 256 {
            self.shape_cache.clear();
        }
        self.shape_cache.insert(
            key,
            ShapedRun {
                text: text.to_string(),
                family: family.to_string(),
                glyphs,
                width: pen_x,
                ascent: primary_metrics.ascent,
                descent: primary_metrics.descent,
            },
        );
        key
    }

    /// Where each character of `text` starts, and where the last one ends (DIP from the first).
    pub fn caret_stops(&mut self, text: &str, family: &str, size: f32, weight: u16) -> Vec<f32> {
        let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
        ends.map(|i| self.measure_text_width(&text[..i], family, size, weight)).collect()
    }

    /// Every font on this computer that can write text, by name, after the built-in ones.
    pub fn font_families(&self) -> Vec<FontFamily> {
        system_font_families()
    }

    pub fn measure_text_width(&mut self, text: &str, family: &str, size: f32, weight: u16) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let key = self.ensure_shaped_run(text, family, size.max(6.0), weight);
        self.shape_cache.get(&key).map(|r| r.width).unwrap_or(0.0)
    }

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
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let _ = accent;
        let (top_c, bot_c, rim_c) = if primary {
            let h: f32 = if hovered { 0.09 } else { 0.0 };
            (
                Rgba::new(1.0, 1.0, 1.0, (0.38_f32 + h).min(0.55)),
                Rgba::new(1.0, 1.0, 1.0, 0.18 + h * 0.5),
                Rgba::new(1.0, 1.0, 1.0, if hovered { 0.80 } else { 0.62 }),
            )
        } else if active {
            let h = if hovered { 0.08 } else { 0.0 };
            (
                Rgba::new(1.0, 1.0, 1.0, 0.30 + h),
                Rgba::new(1.0, 1.0, 1.0, 0.12 + h * 0.5),
                Rgba::new(1.0, 1.0, 1.0, if hovered { 0.66 } else { 0.54 }),
            )
        } else {
            let h = if hovered { 0.11 } else { 0.0 };
            (
                Rgba::new(1.0, 1.0, 1.0, 0.22 + h),
                Rgba::new(1.0, 1.0, 1.0, 0.06 + h * 0.5),
                Rgba::new(1.0, 1.0, 1.0, if hovered { 0.50 } else { 0.32 }),
            )
        };
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(cx, cy - r),
            Point::from_xy(cx, cy + r),
            vec![
                GradientStop::new(0.0, top_c.to_skia()),
                GradientStop::new(1.0, bot_c.to_skia()),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader: grad,
                anti_alias: true,
                ..Default::default()
            };
            self.with_clip_mask(
                (cx - r) * s - 1.0,
                (cy - r) * s - 1.0,
                (cx + r) * s + 1.0,
                (cy + r) * s + 1.0,
                |mask| {
                    if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                        pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
                    }
                },
            );
        }
        self.draw_circle(
            cx,
            cy,
            (r - 0.5).max(1.0),
            if primary { 1.2 } else { 1.0 },
            rim_c,
        );
    }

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
        let Some(path) = Self::rounded_rect_path(x, y, w, h, rad) else {
            return;
        };
        let _ = accent;
        let (top_c, bot_c, rim_c) = if active {
            let hv = if hovered { 0.08 } else { 0.0 };
            (
                Rgba::new(1.0, 1.0, 1.0, 0.28 + hv),
                Rgba::new(1.0, 1.0, 1.0, 0.13 + hv * 0.6),
                Rgba::new(1.0, 1.0, 1.0, if hovered { 0.66 } else { 0.54 }),
            )
        } else {
            let hv = if hovered { 0.10 } else { 0.0 };
            (
                Rgba::new(1.0, 1.0, 1.0, 0.18 + hv),
                Rgba::new(1.0, 1.0, 1.0, 0.07 + hv * 0.6),
                Rgba::new(1.0, 1.0, 1.0, if hovered { 0.44 } else { 0.28 }),
            )
        };
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x, y + h),
            vec![
                GradientStop::new(0.0, top_c.to_skia()),
                GradientStop::new(1.0, bot_c.to_skia()),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader: grad,
                anti_alias: true,
                ..Default::default()
            };
            self.with_clip_mask(
                x * s - 1.0,
                y * s - 1.0,
                (x + w) * s + 1.0,
                (y + h) * s + 1.0,
                |mask| {
                    if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                        pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
                    }
                },
            );
        }
        self.draw_rounded_rect(
            x + 0.5,
            y + 0.5,
            (w - 1.0).max(1.0),
            (h - 1.0).max(1.0),
            (rad - 0.5).max(1.0),
            1.0,
            rim_c,
        );
    }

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
        let Some(path) = Self::rounded_rect_path(x, y, w, h, rad) else {
            return;
        };
        let tf = self.transform();
        let s = self.scale;
        self.ensure_pixmap();
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x, y + h),
            vec![
                GradientStop::new(
                    0.0,
                    Rgba::new(
                        0.72 + tint.r * 0.28,
                        0.76 + tint.g * 0.24,
                        0.82 + tint.b * 0.18,
                        0.15 + 0.05 * spec,
                    )
                    .to_skia(),
                ),
                GradientStop::new(
                    1.0,
                    Rgba::new(
                        0.12 + tint.r * 0.24,
                        0.14 + tint.g * 0.22,
                        0.18 + tint.b * 0.20,
                        0.16,
                    )
                    .to_skia(),
                ),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader: grad,
                anti_alias: true,
                ..Default::default()
            };
            self.with_clip_mask(
                x * s - 1.0,
                y * s - 1.0,
                (x + w) * s + 1.0,
                (y + h) * s + 1.0,
                |mask| {
                    if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
                        pm.fill_path(&path, &paint, FillRule::Winding, tf, mask);
                    }
                },
            );
        }
        self.draw_rounded_rect(
            x + 0.5,
            y + 0.5,
            (w - 1.0).max(1.0),
            (h - 1.0).max(1.0),
            (rad - 0.5).max(1.0),
            1.0,
            Rgba::new(1.0, 1.0, 1.0, 0.22 + 0.14 * spec),
        );
    }

    fn rasterize_glyph(&mut self, key: GlyphKey, px_size: f32) {
        if self.glyph_cache.contains_key(&key) {
            return;
        }
        if self.glyph_cache.len() > 512 {
            self.glyph_cache.clear();
        }
        let entry = &self.fonts[key.font_idx as usize];
        let font_ref = entry.as_ref();
        let mut builder = self
            .scale_ctx
            .builder(font_ref)
            .size(px_size)
            .hint(key.hint);
        if entry.has_wght {
            builder = builder.variations(&[("wght", key.weight as f32)]);
        }
        let mut scaler = builder.build();
        let sub_off = Vector::new((key.sub_x as f32) * 0.25, 0.0);
        let img = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
            Source::Bitmap(StrikeWith::BestFit),
        ])
        .offset(sub_off)
        .render(&mut scaler, key.glyph_id);

        let val = img.and_then(|im| {
            if im.placement.width == 0 || im.placement.height == 0 {
                return None;
            }
            let (is_color, data) = match im.content {
                Content::Mask => (false, im.data),
                Content::Color => (true, im.data),
                Content::SubpixelMask => {
                    let pixels = (im.placement.width * im.placement.height) as usize;
                    let mut mask = Vec::with_capacity(pixels);
                    for px in im.data.as_chunks::<4>().0 {
                        mask.push(((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8);
                    }
                    (false, mask)
                }
            };
            Some(RasterGlyph {
                left: im.placement.left,
                top: im.placement.top,
                width: im.placement.width as i32,
                height: im.placement.height as i32,
                is_color,
                data,
            })
        });
        self.glyph_cache.insert(key, val);
    }

    /// API parity with the Windows renderer (text here is already snapped to physical pixels).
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
        self.draw_text(
            text,
            x,
            y,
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
        self.scale.max(0.5)
    }

    /// API parity with the Windows renderer (text here is already snapped to physical pixels).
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
        self.draw_text(
            text,
            x,
            y,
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
        if text.is_empty() || w <= 1.0 || h <= 1.0 || color.a <= 0.001 {
            return;
        }
        let raw = color;
        let color = self.ink(raw);
        // Dark text of its own colour (on an accent button) already has what it needs behind it.
        let own_dark = raw == color && color.is_dark();
        let edge = if crisp_shadow && !own_dark { self.text_edge } else { TextEdge::None };
        let scale = self.scale;
        let box_x = (x * scale).round();
        let box_y = (y * scale).round();
        let box_w = (w * scale).round();
        let box_h = (h * scale).round();

        let mut clip = ClipRect {
            x0: box_x.clamp(0.0, self.phys_w as f32) as i32,
            y0: box_y.clamp(0.0, self.phys_h as f32) as i32,
            x1: (box_x + box_w).clamp(0.0, self.phys_w as f32) as i32,
            y1: (box_y + box_h).clamp(0.0, self.phys_h as f32) as i32,
        };
        if let Some(active) = self.active_clip_rect() {
            clip = clip.intersect(active);
        }
        if clip.x0 >= clip.x1 || clip.y0 >= clip.y1 {
            return;
        }

        let px_size = (size * scale).max(6.0);
        let px_tenths = (px_size * 10.0).round().clamp(40.0, 4000.0) as u16;
        let wt = weight.clamp(100, 900);
        let hint = self.hint_text;

        let skey = self.ensure_shaped_run(text, family, px_size, wt);
        let (run_w, run_ascent, run_descent, glyph_count) = match self.shape_cache.get(&skey) {
            Some(r) if !r.glyphs.is_empty() => (r.width, r.ascent, r.descent, r.glyphs.len()),
            _ => return,
        };

        let start_x = match align {
            TextAlign::Left => box_x,
            TextAlign::Center => box_x + ((box_w - run_w) * 0.5),
            TextAlign::Right => box_x + (box_w - run_w),
        };
        let baseline_y = box_y + (box_h + run_ascent - run_descent) * 0.5;

        let mut positioned = std::mem::take(&mut self.positioned_scratch);
        positioned.clear();
        positioned.reserve(glyph_count);
        if let Some(run) = self.shape_cache.get(&skey) {
            for g in &run.glyphs {
                let fx = start_x + g.x;
                let gx = fx.floor() as i32;
                let sub_x = (((fx - gx as f32) * 4.0) as u8).min(3);
                let gy = (baseline_y + g.y).round() as i32;
                positioned.push((
                    GlyphKey {
                        font_idx: g.font_idx,
                        glyph_id: g.glyph_id,
                        px_tenths,
                        weight: wt,
                        sub_x,
                        hint,
                    },
                    gx,
                    gy,
                ));
            }
        }
        for &(key, _, _) in &positioned {
            if !self.glyph_cache.contains_key(&key) {
                self.rasterize_glyph(key, px_size);
            }
        }

        self.ensure_pixmap();
        if let Some(pm) = self.pixmap.borrow_mut().as_mut() {
            let dst_w = self.phys_w as i32;
            let data = pm.data_mut();

            if edge == TextEdge::Glow {
                let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u32;
                let glow = color.glow();
                let near = (0.7 * scale).round().max(1.0) as i32;
                let far = ((1.4 * scale).round() as i32).max(near + 1);
                for (d, a) in [(far, 0.10), (near, 0.26)] {
                    let k = (d as f32 * 0.7).round() as i32;
                    for (dx, dy) in [(0, -d), (k, -k), (d, 0), (k, k), (0, d), (-k, k), (-d, 0), (-k, -k)] {
                        for &(key, gx, gy) in &positioned {
                            if let Some(Some(rg)) = self.glyph_cache.get(&key) {
                                let (r, g, b) = (byte(glow.r), byte(glow.g), byte(glow.b));
                                blit_glyph_u8(data, dst_w, rg, gx + dx, gy + dy, r, g, b, byte(glow.a * a), clip);
                            }
                        }
                    }
                }
            } else if edge == TextEdge::Shadow && !color.is_dark() {
                let shadow_off = scale.round().max(1.0) as i32;
                let sa = ((0.52 * color.a).clamp(0.0, 1.0) * 255.0).round() as u32;
                for &(key, gx, gy) in &positioned {
                    if let Some(Some(rg)) = self.glyph_cache.get(&key) {
                        blit_glyph_u8(data, dst_w, rg, gx, gy + shadow_off, 0, 0, 0, sa, clip);
                    }
                }
            }
            let sr = (color.r.clamp(0.0, 1.0) * 255.0).round() as u32;
            let sg = (color.g.clamp(0.0, 1.0) * 255.0).round() as u32;
            let sb = (color.b.clamp(0.0, 1.0) * 255.0).round() as u32;
            let sa = (color.a.clamp(0.0, 1.0) * 255.0).round() as u32;
            for &(key, gx, gy) in &positioned {
                if let Some(Some(rg)) = self.glyph_cache.get(&key) {
                    blit_glyph_u8(data, dst_w, rg, gx, gy, sr, sg, sb, sa, clip);
                }
            }
        }
        self.positioned_scratch = positioned;
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn blit_glyph_u8(
    data: &mut [u8],
    dst_w: i32,
    rg: &RasterGlyph,
    gx: i32,
    gy: i32,
    sr: u32,
    sg: u32,
    sb: u32,
    sa: u32,
    clip: ClipRect,
) {
    let gx0 = gx + rg.left;
    let gy0 = gy - rg.top;
    let row_start = (clip.y0 - gy0).max(0);
    let row_end = (clip.y1 - gy0).min(rg.height);
    let col_start = (clip.x0 - gx0).max(0);
    let col_end = (clip.x1 - gx0).min(rg.width);
    if row_start >= row_end || col_start >= col_end {
        return;
    }

    let gw = rg.width as usize;
    let dw = dst_w as usize;
    if !rg.is_color {
        for row in row_start..row_end {
            let py = (gy0 + row) as usize;
            let src_row = (row as usize) * gw;
            let dst_row = py * dw;
            for col in col_start..col_end {
                let cov = rg.data[src_row + col as usize] as u32;
                if cov == 0 {
                    continue;
                }
                let a = (cov * sa + 127) / 255;
                if a == 0 {
                    continue;
                }
                let p_off = (dst_row + (gx0 + col) as usize) * 4;
                if a == 255 {
                    data[p_off] = sr as u8;
                    data[p_off + 1] = sg as u8;
                    data[p_off + 2] = sb as u8;
                    data[p_off + 3] = 255;
                } else {
                    let inv = 255 - a;
                    let dr = data[p_off] as u32;
                    let dg = data[p_off + 1] as u32;
                    let db = data[p_off + 2] as u32;
                    let da = data[p_off + 3] as u32;
                    data[p_off] = ((sr * a + dr * inv + 127) / 255).min(255) as u8;
                    data[p_off + 1] = ((sg * a + dg * inv + 127) / 255).min(255) as u8;
                    data[p_off + 2] = ((sb * a + db * inv + 127) / 255).min(255) as u8;
                    data[p_off + 3] = (a + (da * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    } else {
        for row in row_start..row_end {
            let py = (gy0 + row) as usize;
            let src_row = (row as usize) * gw;
            let dst_row = py * dw;
            for col in col_start..col_end {
                let s_off = (src_row + col as usize) * 4;
                let ca = rg.data[s_off + 3] as u32;
                if ca == 0 {
                    continue;
                }
                let a = (ca * sa + 127) / 255;
                let cr = rg.data[s_off] as u32;
                let cg = rg.data[s_off + 1] as u32;
                let cb = rg.data[s_off + 2] as u32;
                let p_off = (dst_row + (gx0 + col) as usize) * 4;
                let inv = 255 - a;
                let dr = data[p_off] as u32;
                let dg = data[p_off + 1] as u32;
                let db = data[p_off + 2] as u32;
                let da = data[p_off + 3] as u32;
                data[p_off] = ((cr * a + dr * inv + 127) / 255).min(255) as u8;
                data[p_off + 1] = ((cg * a + dg * inv + 127) / 255).min(255) as u8;
                data[p_off + 2] = ((cb * a + db * inv + 127) / 255).min(255) as u8;
                data[p_off + 3] = (a + (da * inv + 127) / 255).min(255) as u8;
            }
        }
    }
}

#[inline]
fn swizzle_rgba_to_bgra_slice(src: &[u8], dst: &mut [u8]) {
    for (d, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0.iter())
    {
        let px = u32::from_ne_bytes(*s);
        #[cfg(target_endian = "little")]
        let swapped = (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
        #[cfg(target_endian = "big")]
        let swapped = (px & 0x00FF_00FF) | ((px & 0xFF00_0000) >> 16) | ((px & 0x0000_FF00) << 16);
        *d = swapped.to_ne_bytes();
    }
}

#[cfg(target_os = "linux")]
fn fc_match_path(pattern: &str) -> Option<String> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() || !std::path::Path::new(&path).is_file() {
        return None;
    }
    Some(path)
}

#[cfg(target_os = "linux")]
fn system_font_for_family(family: &str) -> Option<String> {
    fc_match_path(family)
}

#[cfg(target_os = "linux")]
fn system_fallback_paths_for_char(cp: u32) -> Vec<String> {
    let pattern = format!(":charset={cp:x}");
    fc_match_path(&pattern).into_iter().collect()
}

/// Text fonts by name; the second question is which of them also have Vietnamese letters.
#[cfg(target_os = "linux")]
fn system_font_families() -> Vec<FontFamily> {
    let list = |pattern: &str| -> std::collections::BTreeSet<String> {
        let out = Command::new("fc-list").args([pattern, "family"]).output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        text.lines().filter_map(|l| l.split(',').next()).map(|n| n.trim().to_string()).collect()
    };
    let viet = list(":charset=1ec7");
    let latin = list(":charset=61").into_iter().filter(|n| !n.is_empty());
    latin.map(|name| FontFamily { viet: viet.contains(&name), name }).collect()
}

/// The ones `system_font_for_family` can find.
#[cfg(target_os = "macos")]
fn system_font_families() -> Vec<FontFamily> {
    ["SF Pro", "Helvetica Neue", "Menlo", "PingFang SC"]
        .map(|n| FontFamily { name: n.to_string(), viet: n != "PingFang SC" })
        .into()
}

#[cfg(target_os = "macos")]
fn system_font_for_family(family: &str) -> Option<String> {
    let candidates: &[&str] = if family.eq_ignore_ascii_case("SF Pro")
        || family.eq_ignore_ascii_case("SF Pro Text")
        || family.eq_ignore_ascii_case("SF Pro Display")
        || family.eq_ignore_ascii_case("System")
    {
        &["/System/Library/Fonts/SFNS.ttf"]
    } else if family.eq_ignore_ascii_case("Helvetica Neue") {
        &["/System/Library/Fonts/HelveticaNeue.ttc"]
    } else if family.eq_ignore_ascii_case("Menlo") {
        &["/System/Library/Fonts/Menlo.ttc"]
    } else if family.eq_ignore_ascii_case("PingFang SC") || family.eq_ignore_ascii_case("PingFang") {
        &[
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Supplemental/PingFang.ttc",
        ]
    } else {
        &[]
    };
    for &p in candidates {
        if std::path::Path::new(p).is_file() {
            return Some(p.to_string());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn system_fallback_paths_for_char(cp: u32) -> Vec<String> {
    let candidates: &[&str] = if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
        &[
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/SFNS.ttf",
        ]
    } else if (0x3040..=0x30FF).contains(&cp) {
        &[
            "/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/PingFang.ttc",
        ]
    } else if (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) {
        &[
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ]
    } else if cp >= 0x1F000 {
        &[
            "/System/Library/Fonts/Apple Color Emoji.ttc",
            "/System/Library/Fonts/Apple Symbols.ttf",
        ]
    } else {
        &[
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Apple Symbols.ttf",
            "/System/Library/Fonts/PingFang.ttc",
        ]
    };
    candidates
        .iter()
        .filter(|p| std::path::Path::new(p).is_file())
        .map(|p| (*p).to_string())
        .collect()
}

fn rgba_image_to_pixmap(img: &image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    let mut pm = Pixmap::new(w, h)?;
    let dst = pm.data_mut();
    for (d, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(img.as_raw().as_chunks::<4>().0.iter())
    {
        let a = s[3] as u16;
        d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
        d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
        d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
        d[3] = s[3];
    }
    Some(pm)
}

fn extract_dominant_tint(img: &image::RgbaImage) -> Rgba {
    let mut bins = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 12];
    let mut avg_r = 0.0f32;
    let mut avg_g = 0.0f32;
    let mut avg_b = 0.0f32;
    let mut avg_n = 0.0f32;

    for px in img.pixels() {
        if px[3] < 96 {
            continue;
        }
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        avg_r += r;
        avg_g += g;
        avg_b += b;
        avg_n += 1.0;

        let maxc = r.max(g).max(b);
        let minc = r.min(g).min(b);
        let delta = maxc - minc;
        if delta < 0.08 || maxc < 0.14 || (maxc > 0.94 && minc > 0.85) {
            continue;
        }
        let sat = delta / maxc.max(0.001);
        let hue = if (maxc - r).abs() < 0.0001 {
            ((g - b) / delta).rem_euclid(6.0)
        } else if (maxc - g).abs() < 0.0001 {
            ((b - r) / delta) + 2.0
        } else {
            ((r - g) / delta) + 4.0
        };
        let idx = ((hue * 2.0) as usize).min(11);
        let weight = sat * sat * (0.4 + 0.6 * maxc);
        bins[idx].0 += r * weight;
        bins[idx].1 += g * weight;
        bins[idx].2 += b * weight;
        bins[idx].3 += weight;
    }

    if let Some(best) = bins
        .iter()
        .max_by(|a, b| a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|b| b.3 > 0.05)
    {
        return Rgba::new(
            (best.0 / best.3).clamp(0.18, 0.92),
            (best.1 / best.3).clamp(0.18, 0.92),
            (best.2 / best.3).clamp(0.18, 0.92),
            1.0,
        );
    }

    if avg_n > 0.0 {
        Rgba::new(
            (avg_r / avg_n).clamp(0.18, 0.85),
            (avg_g / avg_n).clamp(0.18, 0.85),
            (avg_b / avg_n).clamp(0.18, 0.85),
            1.0,
        )
    } else {
        Rgba::new(0.22, 0.56, 0.88, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::perf::HardwareProfile;
    use crate::ui::UiState;
    use std::time::Instant;

    #[test]
    fn linux_renderer_dirty_swizzle_text_and_bench() {
        let mut r = NativeRenderer::new(704, 506, 96.0 * 1.1).expect("init renderer");
        let mut bgra = vec![0u8; 704 * 506 * 4];
        let mut ui = UiState::new(
            AppConfig::default(),
            HardwareProfile {
                detected_refresh_hz: 60,
                effective_fps_target: 60,
                effective_hit_test_hz: 60,
                cpu_cores: 8,
                total_ram_gb: 16.0,
                app_ram_mb: 8.0,
            },
        );
        ui.media.has_session = true;
        ui.media.is_playing = true;
        ui.media.title = "Tiếng Việt — テスト曲".to_string();
        ui.media.artist = "Artist Name".to_string();

        // Warm caches once then measure 60 frames each: Idle Pill, Now Playing, Studio
        ui.tick(0.016);
        ui.render(&mut r);
        let t0 = Instant::now();
        for _ in 0..60 {
            ui.render(&mut r);
            let d = r.take_present_dirty();
            r.swizzle_rect_to_bgra(&mut bgra, d);
        }
        let idle_us = t0.elapsed().as_micros() / 60;

        ui.expanded = true;
        for _ in 0..40 {
            ui.tick(0.033);
        }
        ui.render(&mut r);
        let t1 = Instant::now();
        for _ in 0..60 {
            ui.render(&mut r);
            let d = r.take_present_dirty();
            r.swizzle_rect_to_bgra(&mut bgra, d);
        }
        let np_us = t1.elapsed().as_micros() / 60;

        ui.settings_open = true;
        for _ in 0..40 {
            ui.tick(0.033);
        }
        ui.render(&mut r);
        let t2 = Instant::now();
        for _ in 0..60 {
            ui.render(&mut r);
            let d = r.take_present_dirty();
            r.swizzle_rect_to_bgra(&mut bgra, d);
        }
        let studio_us = t2.elapsed().as_micros() / 60;
        eprintln!(
            "BENCH_US: idle_pill={idle_us}us now_playing={np_us}us studio={studio_us}us (cap={:.0}x{:.0})",
            ui.capsule_rect.w, ui.capsule_rect.h
        );
        assert!(bgra.iter().any(|&b| b != 0));

        r.trim_gpu_memory();
        assert!(r.pixmap.borrow().is_none());
        r.begin_frame("crisp");
        assert!(r.pixmap.borrow().is_some());
    }
}
