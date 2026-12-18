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
    D2D1CreateFactory, ID2D1Factory, CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, D2D1_FACTORY_TYPE_MULTI_THREADED,
};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};

/// Native D2D1 Gaussian Blur effect bridged into Windows.UI.Composition (zero Win2D dependency!).
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlurEffect {
    name: Mutex<HSTRING>,
    blur_amount: f32,
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for GaussianBlurEffect_Impl {}

impl IGraphicsEffect_Impl for GaussianBlurEffect_Impl {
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

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlurEffect_Impl {
    fn GetEffectId(&self) -> windows::core::Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> windows::core::Result<()> {
        let s = unsafe { name.to_string().unwrap_or_default() };
        unsafe {
            match s.as_str() {
                "BlurAmount" => {
                    *index = 0; // D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION
                    *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
                    Ok(())
                }
                _ => Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_INVALIDARG,
                )),
            }
        }
    }

    fn GetPropertyCount(&self) -> windows::core::Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> windows::core::Result<IPropertyValue> {
        let insp = match index {
            0 => PropertyValue::CreateSingle(self.blur_amount)?, // StandardDeviation (px)
            1 => PropertyValue::CreateUInt32(1)?,                // Optimization: Balanced (required for crisp DWM HostBackdrop blur!)
            2 => PropertyValue::CreateUInt32(1)?,                // BorderMode: Hard (clean edges!)
            _ => {
                return Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_INVALIDARG,
                ))
            }
        };
        insp.cast()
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

/// Native D2D1 Saturation boost chained after GaussianBlur for luminous Apple-style Liquid Glass!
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
    bar_visuals: Vec<(SpriteVisual, CompositionGeometricClip)>,
    bar_last: Vec<BarBlock>,
    /// Builds the outlines of the "soft" blocks (Windows may read them from its own thread).
    path_factory: Option<ID2D1Factory>,
    /// Near-invisible backdrop strip under the bar (see `update_bar`).
    bar_reach: Option<SpriteVisual>,
    /// Top Bar popup and notification card: a blurred-backdrop sprite each (same brush), above the
    /// Island's.
    panel_visual: [Option<(SpriteVisual, CompositionRoundedRectangleGeometry)>; 2],
    panel_last: [(f32, f32, f32, f32, f32, f32); 2],
}

impl Drop for CompositionBackdrop {
    fn drop(&mut self) {
        // Explicitly close the DesktopWindowTarget so recreating it after device_lost never hits
        // DCOMPOSITION_ERROR_WINDOW_ALREADY_COMPOSED while WinRT refcounts unwind.
        let _ = self._target.Close();
        let _ = self.compositor.Close();
    }
}

fn build_blur_brush(
    compositor: &Compositor,
    host_backdrop: &windows::UI::Composition::CompositionBackdropBrush,
    blur_sigma: f32,
    saturation: f32,
) -> Result<windows::UI::Composition::CompositionEffectBrush, String> {
    let src_param = CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))
        .map_err(|e| e.to_string())?;
    let backdrop: IGraphicsEffectSource = src_param.cast().map_err(|e| e.to_string())?;
    // The host backdrop is already blurred by Windows: a sigma of 0 uses it as it is (no
    // second blur pass for DWM to redo whenever what is behind changes).
    let blur: IGraphicsEffectSource = if blur_sigma > 0.0 {
        GaussianBlurEffect {
            name: Mutex::new(HSTRING::from("Blur")),
            blur_amount: blur_sigma,
            source: backdrop,
        }
        .into()
    } else {
        backdrop
    };
    let sat: IGraphicsEffect = SaturationEffect {
        name: Mutex::new(HSTRING::from("Sat")),
        saturation,
        source: blur,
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
            let clear_brush = build_blur_brush(&compositor, &host_backdrop, 0.0, 1.55)?;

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
                bar_reach: None,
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
                        build_blur_brush(&self.compositor, &self.host_backdrop, 18.0, 1.35).ok();
                }
                if let Some(ref fb) = self.frosted_brush {
                    let _ = self.backdrop_visual.SetBrush(fb);
                }
            } else {
                let _ = self.backdrop_visual.SetBrush(&self.clear_brush);
            }
            for (v, _) in &self.bar_visuals {
                let _ = v.SetBrush(&self.current_brush());
            }
            if let Some(ref v) = self.bar_reach {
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
        let brush = self.current_brush();
        while self.bar_visuals.len() < blocks.len() {
            let created = (|| -> windows::core::Result<_> {
                let v = self.compositor.CreateSpriteVisual()?;
                v.SetBrush(&brush)?;
                let clip = self.compositor.CreateGeometricClip()?;
                v.SetClip(&clip)?;
                self._root.Children()?.InsertAtBottom(&v)?;
                Ok((v, clip))
            })();
            match created {
                Ok(pair) => self.bar_visuals.push(pair),
                Err(_) => return,
            }
        }
        if self.bar_reach.is_none() && !blocks.is_empty() {
            // DWM blurs the backdrop only inside the bounds of the window's backdrop visuals. A
            // near-invisible strip under the bar keeps those bounds reaching below the bar at all
            // times, so the bar's blur does not shift when the Island popup's backdrop appears.
            self.bar_reach = (|| -> windows::core::Result<_> {
                let v = self.compositor.CreateSpriteVisual()?;
                v.SetBrush(&brush)?;
                v.SetOpacity(0.01)?;
                self._root.Children()?.InsertAtBottom(&v)?;
                Ok(v)
            })()
            .ok();
        }
        if self.path_factory.is_none() && blocks.iter().any(|k| k.soft) {
            self.path_factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None) }.ok();
        }
        for (i, (v, clip)) in self.bar_visuals.iter().enumerate() {
            let Some(k) = blocks.get(i) else {
                let _ = v.SetIsVisible(false);
                continue;
            };
            let _ = self.place_bar_visual(v, clip, k);
        }
        if let Some(ref v) = self.bar_reach {
            let Some(left) = blocks.iter().map(|k| k.x).reduce(f32::min) else {
                let _ = v.SetIsVisible(false);
                return;
            };
            let right = blocks.iter().map(|k| k.x + k.w).fold(left, f32::max);
            let bottom = blocks.iter().map(|k| k.y + k.h).fold(0.0, f32::max);
            let reach = (64.0 * blocks[0].unit).round();
            let _ = v.SetOffset(Vector3 { X: left, Y: bottom, Z: 0.0 });
            let _ = v.SetSize(Vector2 { X: right - left, Y: reach });
            let _ = v.SetIsVisible(true);
        }
    }

    /// One bar block's blur sprite: a rounded rect cut by the screen edges, or the soft outline.
    fn place_bar_visual(&self, v: &SpriteVisual, clip: &CompositionGeometricClip, k: &BarBlock) -> windows::core::Result<()> {
        let (x, y, w, h) = if k.soft {
            let f = (SOFT_FLARE * k.unit).ceil();
            (k.x - f, k.y, k.w + f * 2.0, k.h)
        } else {
            k.rounded()
        };
        v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        v.SetSize(Vector2 { X: w, Y: h })?;
        if k.soft {
            let factory = self.path_factory.as_ref().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let local = BarBlock { x: k.x - x, y: 0.0, ..*k };
            let path = CompositionPath::Create(&crate::barshape::SoftSource::create(factory, local)?)?;
            clip.SetGeometry(&self.compositor.CreatePathGeometryWithPath(&path)?)?;
        } else {
            let geom = self.compositor.CreateRoundedRectangleGeometry()?;
            geom.SetSize(Vector2 { X: w, Y: h })?;
            let r = k.r.min(w * 0.5).min(h * 0.5).max(0.0);
            geom.SetCornerRadius(Vector2 { X: r, Y: r })?;
            clip.SetGeometry(&geom)?;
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
