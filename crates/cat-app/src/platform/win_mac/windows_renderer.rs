//! Use a layered bitmap if every GPU/backend pair for this HWND is opaque.
use super::layered::LayeredWindow;
use cat_core::RenderState;
use cat_render::{CatRenderer, DotStyle, SkinSource, software::SoftwareRenderer};
use tracing::warn;
use wgpu::SurfaceError;
use winit::window::Window;

pub(super) enum WindowsRenderer {
    Gpu(Box<CatRenderer<'static>>),
    Layered {
        layer: LayeredWindow,
        raster: Box<SoftwareRenderer>,
        size: (u32, u32),
        dpi: f32,
    },
}

impl WindowsRenderer {
    pub(super) fn layered(window: &Window, skin: SkinSource) -> Result<Self, String> {
        let inner = window.inner_size();
        let size = (inner.width.max(1), inner.height.max(1));
        Ok(Self::Layered {
            layer: LayeredWindow::new(window, size.0, size.1)?,
            raster: Box::new(SoftwareRenderer::new(skin)),
            size,
            dpi: window.scale_factor() as f32,
        })
    }

    pub(super) fn reload_skin(&mut self, skin: SkinSource) {
        match self {
            Self::Gpu(gpu) => gpu.reload_skin(skin),
            Self::Layered { raster, .. } => raster.reload_skin(skin),
        }
    }

    pub(super) fn viewport_logical(&self) -> (f32, f32) {
        match self {
            Self::Gpu(gpu) => gpu.viewport_logical(),
            Self::Layered { size, dpi, .. } => (size.0 as f32 / dpi, size.1 as f32 / dpi),
        }
    }

    pub(super) fn resize(&mut self, width: u32, height: u32, scale: f32) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        match self {
            Self::Gpu(gpu) => gpu.resize(width, height, scale),
            Self::Layered {
                layer,
                raster,
                size,
                dpi,
            } => {
                if *size != (width, height) || *dpi != scale {
                    layer.resize(width, height)?;
                    *size = (width, height);
                    *dpi = scale;
                    raster.reset_motion();
                }
            }
        }
        Ok(())
    }

    pub(super) fn reconfigure_surface(&self) {
        if let Self::Gpu(gpu) = self {
            gpu.reconfigure_surface();
        }
    }

    pub(super) fn present_transparent_frame(&self) -> Result<(), SurfaceError> {
        match self {
            Self::Gpu(gpu) => gpu.present_transparent_frame(),
            // LayeredWindow initializes the DIB with transparent black.
            Self::Layered { layer, .. } => layer.present().map_err(layer_error),
        }
    }

    pub(super) fn render(
        &mut self,
        state: &RenderState,
        dot: &DotStyle,
        scale: f32,
    ) -> Result<(), SurfaceError> {
        match self {
            Self::Gpu(gpu) => gpu.render(state, dot, scale),
            Self::Layered {
                layer,
                raster,
                size,
                dpi,
            } => {
                raster.render(layer.pixels(), *size, *dpi, state, dot, scale);
                layer.present().map_err(layer_error)
            }
        }
    }
}

fn layer_error(err: String) -> SurfaceError {
    warn!("{err}");
    SurfaceError::Other
}
