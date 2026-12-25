// Rustamic (Dynamic Rust) — Top Bar blocks
// SPDX-License-Identifier: GPL-3.0-only
//
// The outline of a "soft" Top Bar block (it curves out into the screen's top edge), for the glass
// drawn by Direct2D and for the clip of its backdrop blur.

use windows::core::{implement, Interface, Result};
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D_POINT_2F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1Geometry, ID2D1GeometrySink, ID2D1PathGeometry, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGeometrySource2DInterop, IGeometrySource2DInterop_Impl};

use crate::ui::{BarBlock, SOFT_FLARE};

/// The soft block's whole shape, or (`outline`) its edge without the screen's top edge and the
/// sides against the screen, in the block's own units.
pub fn soft_path(factory: &ID2D1Factory, b: &BarBlock, outline: bool) -> Result<ID2D1PathGeometry> {
    let (x0, x1, top, bot) = (b.x, b.x + b.w, b.y, b.y + b.h);
    let (f, k) = (SOFT_FLARE * b.unit, b.r.min(b.h * 0.5).min(b.w * 0.5).max(0.0));
    let pt = |x, y| D2D_POINT_2F { x, y };
    let arc = |sink: &ID2D1GeometrySink, x, y, rad, clockwise: bool| unsafe {
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: pt(x, y),
            size: D2D_SIZE_F { width: rad, height: rad },
            rotationAngle: 0.0,
            sweepDirection: if clockwise {
                D2D1_SWEEP_DIRECTION_CLOCKWISE
            } else {
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
            },
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
    };
    let begin = if outline { D2D1_FIGURE_BEGIN_HOLLOW } else { D2D1_FIGURE_BEGIN_FILLED };
    unsafe {
        let geo = factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        if b.edge_l {
            if outline {
                sink.BeginFigure(pt(x0, bot), begin);
            } else {
                sink.BeginFigure(pt(x0, top), begin);
                sink.AddLine(pt(x0, bot));
            }
        } else {
            sink.BeginFigure(pt(x0 - f, top), begin);
            arc(&sink, x0, top + f, f, true);
            sink.AddLine(pt(x0, bot - k));
            arc(&sink, x0 + k, bot, k, false);
        }
        if b.edge_r {
            sink.AddLine(pt(x1, bot));
            if !outline {
                sink.AddLine(pt(x1, top));
            }
        } else {
            sink.AddLine(pt(x1 - k, bot));
            arc(&sink, x1, bot - k, k, false);
            sink.AddLine(pt(x1, top + f));
            arc(&sink, x1 + f, top, f, true);
        }
        sink.EndFigure(if outline { D2D1_FIGURE_END_OPEN } else { D2D1_FIGURE_END_CLOSED });
        sink.Close()?;
        Ok(geo)
    }
}

/// Only the curve (`f` across) a soft block makes at its left or right side.
pub fn curve_path(factory: &ID2D1Factory, f: f32, left: bool) -> Result<ID2D1PathGeometry> {
    let pt = |x, y| D2D_POINT_2F { x, y };
    unsafe {
        let geo = factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        let (from, to) = if left { (pt(0.0, 0.0), pt(f, f)) } else { (pt(0.0, f), pt(f, 0.0)) };
        sink.BeginFigure(from, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: to,
            size: D2D_SIZE_F { width: f, height: f },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.AddLine(if left { pt(f, 0.0) } else { pt(0.0, 0.0) });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geo)
    }
}

/// That curve for Windows.UI.Composition (the backdrop blur's clip), in pixels.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
pub struct CurveSource {
    f: f32,
    left: bool,
    geo: ID2D1Geometry,
}

impl CurveSource {
    pub fn create(factory: &ID2D1Factory, f: f32, left: bool) -> Result<IGeometrySource2D> {
        let geo = curve_path(factory, f, left)?.cast()?;
        Ok(CurveSource { f, left, geo }.into())
    }
}

impl IGeometrySource2D_Impl for CurveSource_Impl {}

impl IGeometrySource2DInterop_Impl for CurveSource_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        Ok(self.geo.clone())
    }

    fn TryGetGeometryUsingFactory(&self, factory: Option<&ID2D1Factory>) -> Result<ID2D1Geometry> {
        let factory = factory.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
        curve_path(factory, self.f, self.left)?.cast()
    }
}
