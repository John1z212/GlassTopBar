use std::cell::RefCell;
use std::sync::Mutex;
use windows::core::{implement, Interface, GUID, HSTRING, PCWSTR};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use crate::ui::{BarBlock, SOFT_FLARE};
use windows::UI::Composition::{
    CompositionEffectSourceParameter, CompositionGeometricClip, CompositionPath, CompositionRoundedRectangleGeometry, Compositor,
    ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, CLSID_D2D1Saturation, D2D1_FACTORY_TYPE_MULTI_THREADED,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};

/// Native D2D1 Saturation boost bridged into Windows.UI.Composition, for luminous Apple-style
/// Liquid Glass.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct SaturationEffect {
    name: Mutex<HSTRING>,
    saturation: f32,
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for SaturationEffect_Impl {}

impl IGraphicsEffect_Impl for SaturationEffect_Impl {
    fn Name(&self) -> windows::core::Result<HSTRING> {
        Ok(self.name.lock().map(|g| g.clone()).unwrap_or_default())
    }

    fn SetName(&self, name: &HSTRING) -> windows::core::Result<()> {
        if let Ok(mut g) = self.name.lock() {
            *g = name.clone();
        }
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for SaturationEffect_Impl {
    fn GetEffectId(&self) -> windows::core::Result<GUID> {
        Ok(CLSID_D2D1Saturation)
    }

    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(
            windows::Win32::Foundation::E_INVALIDARG,
        ))
    }

    fn GetPropertyCount(&self) -> windows::core::Result<u32> {
        Ok(1)
    }

    fn GetProperty(&self, index: u32) -> windows::core::Result<IPropertyValue> {
        if index == 0 {
            PropertyValue::CreateSingle(self.saturation)?.cast()
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetSource(&self, index: u32) -> windows::core::Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ))
        }
    }

    fn GetSourceCount(&self) -> windows::core::Result<u32> {
        Ok(1)
    }
}

thread_local! {
    static DQ_CONTROLLER: RefCell<Option<DispatcherQueueController>> = const { RefCell::new(None) };
}

fn ensure_thread_dispatcher_queue() -> Result<(), String> {
    DQ_CONTROLLER.with(|cell| {
        if cell.borrow().is_some() {
            return Ok(());
        }
        let dq_opts = DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        let controller = unsafe { CreateDispatcherQueueController(dq_opts) }
            .map_err(|e| format!("CreateDispatcherQueueController failed: {e}"))?;
        *cell.borrow_mut() = Some(controller);
        Ok(())
    })
}

/// Real-time DWM GPU Gaussian-blurred + saturation-boosted desktop backdrop strictly clipped
/// to the morphing rounded capsule geometry, composited directly underneath our Direct2D swapchain.
pub struct CompositionBackdrop {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    _root: ContainerVisual,
    host_backdrop: windows::UI::Composition::CompositionBackdropBrush,
    backdrop_visual: SpriteVisual,
    clear_brush: windows::UI::Composition::CompositionEffectBrush,
    frosted_brush: Option<windows::UI::Composition::CompositionEffectBrush>,
    using_frosted: bool,
    clip_geom: CompositionRoundedRectangleGeometry,
    content_visual: SpriteVisual,
    last_rect: (f32, f32, f32, f32, f32, f32),
    /// Top Bar mode: a blurred-backdrop sprite (same brush) under each glass block of the bar.
    bar_visuals: Vec<(SpriteVisual, CompositionGeometricClip, Option<Piece>)>,
    bar_last: Vec<BarBlock>,
    /// Builds the outlines of the "soft" blocks (Windows may read them from its own thread).
    path_factory: Option<ID2D1Factory>,
    /// Top Bar popup and notification card: a blurred-backdrop sprite each (same brush), above the
    /// Island's.
    panel_visual: [Option<(SpriteVisual, CompositionRoundedRectangleGeometry)>; 2],
    panel_last: [(f32, f32, f32, f32, f32, f32); 2],
}

/// A sprite of the bar's blur (window pixels) and what cuts it.
#[derive(Clone, Copy, PartialEq)]
struct Piece {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    cut: Cut,
}

#[derive(Clone, Copy, PartialEq)]
enum Cut {
    /// A rounded rect (x, y, w, h) within the sprite and its radius; what reaches past the sprite
    /// leaves that side square.
    Round((f32, f32, f32, f32), f32),
    /// Where a soft block curves out into the screen's top edge.
    Curve { left: bool },
}

/// The blur under the bar's blocks: a rounded rect each, and for a soft one the curve at either
/// side. The curves keep their shape while a block grows, so Windows has no new outline to cut for
/// every frame.
fn bar_pieces(blocks: &[BarBlock]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for k in blocks {
        if !k.soft {
            let (x, y, w, h) = k.rounded();
            let r = k.r.min(w * 0.5).min(h * 0.5).max(0.0);
            pieces.push(Piece { x, y, w, h, cut: Cut::Round((0.0, 0.0, w, h), r) });
            continue;
        }
        let r = k.r.min(k.w * 0.5).min(k.h * 0.5).max(0.0);
        let (left, right) = (if k.edge_l { r } else { 0.0 }, if k.edge_r { r } else { 0.0 });
        pieces.push(Piece { x: k.x, y: k.y, w: k.w, h: k.h, cut: Cut::Round((-left, -r, k.w + left + right, k.h + r), r) });
        let f = SOFT_FLARE * k.unit;
        if !k.edge_l {
            pieces.push(Piece { x: k.x - f, y: k.y, w: f, h: f, cut: Cut::Curve { left: true } });
        }
        if !k.edge_r {
            pieces.push(Piece { x: k.x + k.w, y: k.y, w: f, h: f, cut: Cut::Curve { left: false } });
        }
    }
    pieces
}

impl Drop for CompositionBackdrop {
    fn drop(&mut self) {
        // Explicitly close the DesktopWindowTarget so recreating it after device_lost never hits
        // DCOMPOSITION_ERROR_WINDOW_ALREADY_COMPOSED while WinRT refcounts unwind.
        let _ = self._target.Close();
        let _ = self.compositor.Close();
    }
}

/// The backdrop, already blurred by Windows, with its colours boosted. No blur of our own on top:
/// DWM redid it for every frame of whatever moves behind (a video), and it could not be told apart.
fn build_backdrop_brush(
    compositor: &Compositor,
    host_backdrop: &windows::UI::Composition::CompositionBackdropBrush,
    saturation: f32,
) -> Result<windows::UI::Composition::CompositionEffectBrush, String> {
    let src_param = CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))
        .map_err(|e| e.to_string())?;
    let backdrop: IGraphicsEffectSource = src_param.cast().map_err(|e| e.to_string())?;
    let sat: IGraphicsEffect = SaturationEffect {
        name: Mutex::new(HSTRING::from("Sat")),
        saturation,
        source: backdrop,
    }
    .into();

    let effect_factory = compositor
        .CreateEffectFactory(&sat)
        .map_err(|e| format!("CreateEffectFactory failed: {e}"))?;
    let effect_brush = effect_factory
        .CreateBrush()
        .map_err(|e| format!("CreateBrush failed: {e}"))?;
    effect_brush
        .SetSourceParameter(&HSTRING::from("backdrop"), host_backdrop)
        .map_err(|e| e.to_string())?;
    Ok(effect_brush)
}

impl CompositionBackdrop {
    pub fn new(
        hwnd: HWND,
        swap_chain: &IDXGISwapChain1,
        phys_w: u32,
        phys_h: u32,
    ) -> Result<Self, String> {
        ensure_thread_dispatcher_queue()?;
        unsafe {
            let compositor =
                Compositor::new().map_err(|e| format!("Compositor::new failed: {e}"))?;

            let desktop_interop: ICompositorDesktopInterop = compositor
                .cast()
                .map_err(|e| format!("Cast ICompositorDesktopInterop failed: {e}"))?;
            let target = desktop_interop
                .CreateDesktopWindowTarget(hwnd, true)
                .map_err(|e| format!("CreateDesktopWindowTarget failed: {e}"))?;

            let root = compositor
                .CreateContainerVisual()
                .map_err(|e| format!("CreateContainerVisual failed: {e}"))?;
            root.SetSize(Vector2 {
                X: phys_w as f32,
                Y: phys_h as f32,
            })
            .map_err(|e| e.to_string())?;
            target.SetRoot(&root).map_err(|e| e.to_string())?;

            // Layer 0 (Bottom): Real-time HostBackdrop with lazy frosted brush (saves a DWM GPU effect graph!)
            let host_backdrop = compositor
                .CreateHostBackdropBrush()
                .map_err(|e| format!("CreateHostBackdropBrush failed: {e}"))?;
            let clear_brush = build_backdrop_brush(&compositor, &host_backdrop, 1.55)?;

            let backdrop_visual = compositor
                .CreateSpriteVisual()
                .map_err(|e| e.to_string())?;
            backdrop_visual
                .SetBrush(&clear_brush)
                .map_err(|e| e.to_string())?;

            let clip_geom = compositor
                .CreateRoundedRectangleGeometry()
                .map_err(|e| e.to_string())?;
            let clip = compositor
                .CreateGeometricClipWithGeometry(&clip_geom)
                .map_err(|e| e.to_string())?;
            backdrop_visual.SetClip(&clip).map_err(|e| e.to_string())?;

            // Layer 1 (Top): Direct2D / DirectWrite swapchain surface
            let interop: ICompositorInterop = compositor
                .cast()
                .map_err(|e| format!("Cast ICompositorInterop failed: {e}"))?;
            let sc_unk: windows::core::IUnknown = swap_chain.cast().map_err(|e| e.to_string())?;
            let surface = interop
                .CreateCompositionSurfaceForSwapChain(&sc_unk)
                .map_err(|e| format!("CreateCompositionSurfaceForSwapChain failed: {e}"))?;
            let surface_brush = compositor
                .CreateSurfaceBrushWithSurface(&surface)
                .map_err(|e| e.to_string())?;

            let content_visual = compositor
                .CreateSpriteVisual()
                .map_err(|e| e.to_string())?;
            content_visual
                .SetBrush(&surface_brush)
                .map_err(|e| e.to_string())?;
            content_visual
                .SetSize(Vector2 {
                    X: phys_w as f32,
                    Y: phys_h as f32,
                })
                .map_err(|e| e.to_string())?;

            let children = root.Children().map_err(|e| e.to_string())?;
            children
                .InsertAtTop(&backdrop_visual)
                .map_err(|e| e.to_string())?;
            children
                .InsertAtTop(&content_visual)
                .map_err(|e| e.to_string())?;

            Ok(Self {
                compositor,
                _target: target,
                _root: root,
                host_backdrop,
                backdrop_visual,
                clear_brush,
                frosted_brush: None,
                using_frosted: false,
                clip_geom,
                content_visual,
                last_rect: (-1.0, -1.0, -1.0, -1.0, -1.0, -1.0),
                bar_visuals: Vec::new(),
                bar_last: Vec::new(),
                path_factory: None,
                panel_visual: [None, None],
                panel_last: [(-1.0, -1.0, -1.0, -1.0, -1.0, -1.0); 2],
            })
        }
    }

    pub fn set_frosted_mode(&mut self, frosted: bool) {
        if self.using_frosted != frosted {
            self.using_frosted = frosted;
            if frosted {
                if self.frosted_brush.is_none() {
                    self.frosted_brush =
                        build_backdrop_brush(&self.compositor, &self.host_backdrop, 1.35).ok();
                }
                if let Some(ref fb) = self.frosted_brush {
                    let _ = self.backdrop_visual.SetBrush(fb);
                }
            } else {
                let _ = self.backdrop_visual.SetBrush(&self.clear_brush);
            }
            for (v, _, _) in &self.bar_visuals {
                let _ = v.SetBrush(&self.current_brush());
            }
            for (v, _) in self.panel_visual.iter().flatten() {
                let _ = v.SetBrush(&self.current_brush());
            }
        }
    }

    /// Blurred backdrop of panel `i` (0 popup, 1 notification card) under its morphing rounded
    /// rect (`Some((x, y, w, h, r))` in window DIPs) with `opacity`, or hidden (`None`).
    pub fn update_panel(
        &mut self,
        i: usize,
        rect: Option<(f32, f32, f32, f32, f32)>,
        dpi_scale: f32,
        opacity: f32,
    ) {
        let op = opacity.clamp(0.0, 1.0);
        let Some((x, y, w, h, r)) = rect.filter(|_| op > 0.005) else {
            if let Some((ref v, _)) = self.panel_visual[i] {
                if self.panel_last[i].5 != 0.0 {
                    let _ = v.SetIsVisible(false);
                }
            }
            self.panel_last[i] = (-1.0, -1.0, -1.0, -1.0, -1.0, 0.0);
            return;
        };
        if self.panel_visual[i].is_none() {
            let brush = self.current_brush();
            let created = (|| -> windows::core::Result<_> {
                let v = self.compositor.CreateSpriteVisual()?;
                v.SetBrush(&brush)?;
                let geom = self.compositor.CreateRoundedRectangleGeometry()?;
                let clip = self.compositor.CreateGeometricClipWithGeometry(&geom)?;
                v.SetClip(&clip)?;
                self._root
                    .Children()?
                    .InsertAbove(&v, &self.backdrop_visual)?;
                Ok((v, geom))
            })();
            match created {
                Ok(pair) => self.panel_visual[i] = Some(pair),
                Err(_) => return,
            }
        }
        let px = x * dpi_scale;
        let py = y * dpi_scale;
        let pw = (w * dpi_scale).max(1.0);
        let ph = (h * dpi_scale).max(1.0);
        let pr = (r * dpi_scale).min(pw * 0.5).min(ph * 0.5).max(0.0);
        let (lx, ly, lw, lh, lr, lo) = self.panel_last[i];
        if (px - lx).abs() < 0.2
            && (py - ly).abs() < 0.2
            && (pw - lw).abs() < 0.2
            && (ph - lh).abs() < 0.2
            && (pr - lr).abs() < 0.2
            && (op - lo).abs() < 0.005
        {
            return;
        }
        self.panel_last[i] = (px, py, pw, ph, pr, op);
        if let Some((ref v, ref geom)) = self.panel_visual[i] {
            let _ = v.SetOffset(Vector3 {
                X: px,
                Y: py,
                Z: 0.0,
            });
            let _ = v.SetSize(Vector2 { X: pw, Y: ph });
            let _ = v.SetOpacity(op);
            let _ = v.SetIsVisible(true);
            let _ = geom.SetSize(Vector2 { X: pw, Y: ph });
            let _ = geom.SetCornerRadius(Vector2 { X: pr, Y: pr });
        }
    }

    fn current_brush(&self) -> windows::UI::Composition::CompositionEffectBrush {
        if self.using_frosted {
            if let Some(ref fb) = self.frosted_brush {
                return fb.clone();
            }
        }
        self.clear_brush.clone()
    }

    /// Top Bar mode: shows the same real-time blurred backdrop under each glass block of the bar
    /// (pixels), or hides it (none). Sits below the Island backdrop.
    pub fn update_bar(&mut self, blocks: &[BarBlock]) {
        let blocks: Vec<BarBlock> = blocks
            .iter()
            .map(|k| BarBlock { x: k.x.round(), y: k.y.round(), w: k.w.round().max(1.0), h: k.h.round().max(1.0), ..*k })
            .collect();
        if self.bar_last == blocks {
            return;
        }
        self.bar_last.clone_from(&blocks);
        if self.path_factory.is_none() && blocks.iter().any(|k| k.soft) {
            self.path_factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None) }.ok();
        }
        let pieces = bar_pieces(&blocks);
        let brush = self.current_brush();
        while self.bar_visuals.len() < pieces.len() {
            let created = (|| -> windows::core::Result<_> {
                let v = self.compositor.CreateSpriteVisual()?;
                v.SetBrush(&brush)?;
                let clip = self.compositor.CreateGeometricClip()?;
                v.SetClip(&clip)?;
                self._root.Children()?.InsertAtBottom(&v)?;
                Ok((v, clip, None))
            })();
            match created {
                Ok(made) => self.bar_visuals.push(made),
                Err(_) => return,
            }
        }
        for i in 0..self.bar_visuals.len() {
            let want = pieces.get(i).copied();
            let (v, clip, last) = &self.bar_visuals[i];
            if *last == want {
                continue;
            }
            let _ = match want {
                Some(p) => self.place_piece(v, clip, *last, p),
                None => v.SetIsVisible(false),
            };
            self.bar_visuals[i].2 = want;
        }
    }

    /// Moves a blur sprite to `p`; it gets a new outline only if that differs from the `last`.
    fn place_piece(&self, v: &SpriteVisual, clip: &CompositionGeometricClip, last: Option<Piece>, p: Piece) -> windows::core::Result<()> {
        v.SetOffset(Vector3 { X: p.x, Y: p.y, Z: 0.0 })?;
        if last.is_none_or(|l| (l.w, l.h, l.cut) != (p.w, p.h, p.cut)) {
            v.SetSize(Vector2 { X: p.w, Y: p.h })?;
            match p.cut {
                Cut::Round((x, y, w, h), r) => {
                    let geom = self.compositor.CreateRoundedRectangleGeometry()?;
                    geom.SetOffset(Vector2 { X: x, Y: y })?;
                    geom.SetSize(Vector2 { X: w, Y: h })?;
                    geom.SetCornerRadius(Vector2 { X: r, Y: r })?;
                    clip.SetGeometry(&geom)?;
                }
                Cut::Curve { left } => {
                    let factory = self.path_factory.as_ref().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
                    let path = CompositionPath::Create(&crate::barshape::CurveSource::create(factory, p.w, left)?)?;
                    clip.SetGeometry(&self.compositor.CreatePathGeometryWithPath(&path)?)?;
                }
            }
        }
        v.SetIsVisible(true)
    }

    pub fn resize_surface(&self, phys_w: u32, phys_h: u32) {
        let sz = Vector2 {
            X: phys_w as f32,
            Y: phys_h as f32,
        };
        let _ = self._root.SetSize(sz);
        let _ = self.content_visual.SetSize(sz);
    }

    /// Synchronizes the GPU Gaussian-blurred backdrop clip to the exact morphing pill rect (240Hz!).
    #[allow(clippy::too_many_arguments)]
    pub fn update_capsule(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        dpi_scale: f32,
        opacity: f32,
    ) {
        let px = x * dpi_scale;
        let py = y * dpi_scale;
        let pw = (w * dpi_scale).max(1.0);
        let ph = (h * dpi_scale).max(1.0);
        let pr = (r * dpi_scale).min(pw * 0.5).min(ph * 0.5).max(0.0);
        let op = opacity.clamp(0.0, 1.0);

        let (lx, ly, lw, lh, lr, lo) = self.last_rect;
        if (px - lx).abs() < 0.2
            && (py - ly).abs() < 0.2
            && (pw - lw).abs() < 0.2
            && (ph - lh).abs() < 0.2
            && (pr - lr).abs() < 0.2
            && (op - lo).abs() < 0.005
        {
            return;
        }
        self.last_rect = (px, py, pw, ph, pr, op);

        let _ = self.backdrop_visual.SetOffset(Vector3 {
            X: px,
            Y: py,
            Z: 0.0,
        });
        let _ = self.backdrop_visual.SetSize(Vector2 { X: pw, Y: ph });
        let _ = self.backdrop_visual.SetIsVisible(op > 0.005);
        let _ = self.backdrop_visual.SetOpacity(op);
        let _ = self.clip_geom.SetSize(Vector2 { X: pw, Y: ph });
        let _ = self.clip_geom.SetCornerRadius(Vector2 { X: pr, Y: pr });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_pieces_make_up_the_glass_outline() {
        use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;
        let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None) }.unwrap();
        let soft = BarBlock { x: 40.0, y: 0.0, w: 130.0, h: 70.0, r: 24.0, soft: true, unit: 1.75, ..Default::default() };
        for k in [soft, BarBlock { edge_l: true, ..soft }, BarBlock { edge_r: true, ..soft }, BarBlock { h: 30.0, ..soft }] {
            let glass = crate::barshape::soft_path(&factory, &k, false).unwrap();
            let pieces = bar_pieces(&[k]);
            for (px, py) in (0..220).flat_map(|x| (0..80).map(move |y| (x as f32 + 0.5, y as f32 + 0.5))) {
                let at = |x, y| D2D_POINT_2F { x, y };
                unsafe {
                    // On the outline itself either may be off by a hair.
                    if glass.StrokeContainsPoint(at(px, py), 1.0, None, None, 0.1).unwrap().as_bool() {
                        continue;
                    }
                    let want = glass.FillContainsPoint(at(px, py), None, 0.1).unwrap().as_bool();
                    let hit = pieces.iter().filter(|p| {
                        let (x, y) = (px - p.x, py - p.y);
                        if x < 0.0 || y < 0.0 || x > p.w || y > p.h {
                            return false;
                        }
                        match p.cut {
                            Cut::Round((l, t, w, h), r) => {
                                let dx = (l + r - x).max(x - (l + w - r)).max(0.0);
                                let dy = (t + r - y).max(y - (t + h - r)).max(0.0);
                                x >= l && y >= t && x <= l + w && y <= t + h && dx * dx + dy * dy <= r * r
                            }
                            Cut::Curve { left } => crate::barshape::curve_path(&factory, p.w, left).unwrap().FillContainsPoint(at(x, y), None, 0.1).unwrap().as_bool(),
                        }
                    });
                    // Exactly one piece: two would blur twice.
                    assert_eq!(hit.count(), want as usize, "at {px},{py}, edges {} {}", k.edge_l, k.edge_r);
                }
            }
        }
    }
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, IDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_SCALING_STRETCH,
        DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};

    #[test]
    fn test_composition_backdrop_initializes() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let hwnd = CreateWindowExW(
                Default::default(),
                windows::core::w!("STATIC"),
                windows::core::w!("test"),
                WS_POPUP,
                0,
                0,
                200,
                100,
                None,
                None,
                None,
                None,
            )
            .expect("CreateWindowExW");

            let mut dev = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
            .expect("D3D11");
            let dev = dev.unwrap();
            let dxgi: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 200,
                Height: 100,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let sc = dxgi.CreateSwapChainForComposition(&dev, &desc, None).unwrap();

            let res = CompositionBackdrop::new(hwnd, &sc, 200, 100);
            if let Err(ref e) = res {
                panic!("CompositionBackdrop::new FAILED: {e}");
            }
            let mut b = res.unwrap();
            b.update_capsule(10.0, 10.0, 180.0, 40.0, 20.0, 1.0, 1.0);
            let _ = DestroyWindow(hwnd);
        }
    }
}
