//! Rasterize directly into a top-down Windows DIB. All tiny-skia inputs use
//! BGRA channel order so no full-screen conversion or extra framebuffer is needed.
use crate::rig::ProceduralCatRig;
use crate::safe_area::{Frame, SafeArea};
use crate::{DotStyle, SkinSource};
use cat_core::{DotMode, RenderState, SpriteSheetMeta};
use tiny_skia::{
    FillRule, FilterQuality, IntSize, Paint, PathBuilder, Pattern, Pixmap, PixmapMut, Rect,
    SpreadMode, Stroke, Transform,
};

#[derive(Default)]
pub struct SoftwareRenderer {
    rig: ProceduralCatRig,
    safe_area: SafeArea,
    atlas: Option<(Pixmap, SpriteSheetMeta)>,
}

impl SoftwareRenderer {
    pub fn new(skin: SkinSource) -> Self {
        let mut renderer = Self::default();
        renderer.reload_skin(skin);
        renderer
    }

    pub fn reload_skin(&mut self, skin: SkinSource) {
        self.reset_motion();
        self.atlas = match skin {
            SkinSource::ProceduralVector => None,
            SkinSource::ExternalSprite(mut atlas) => {
                // PNG data arrives as straight RGBA. Convert once per skin.
                for [r, g, b, a] in atlas.rgba.as_chunks_mut::<4>().0 {
                    let premul = |c: u8| ((u16::from(c) * u16::from(*a) + 127) / 255) as u8;
                    (*r, *g, *b) = (premul(*b), premul(*g), premul(*r));
                }
                IntSize::from_wh(atlas.width, atlas.height)
                    .and_then(|size| Pixmap::from_vec(atlas.rgba, size))
                    .map(|image| (image, atlas.meta))
            }
        };
    }

    pub fn reset_motion(&mut self) {
        self.rig.reset_motion();
        self.safe_area.reset_motion();
    }

    pub fn render(
        &mut self,
        pixels: &mut [u8],
        (width, height): (u32, u32),
        scale_factor: f32,
        state: &RenderState,
        dot_style: &DotStyle,
        cat_scale: f32,
    ) {
        pixels.fill(0);
        if !state.has_cursor {
            return;
        }
        let Some(mut dst) = PixmapMut::from_bytes(pixels, width, height) else {
            return;
        };
        let dpi = scale_factor.max(0.5);
        let viewport = (width as f32 / dpi, height as f32 / dpi);
        let scale = if cat_scale.is_finite() {
            cat_scale.clamp(0.35, 3.)
        } else {
            1.
        };

        if state.show_cat {
            for &((x, y), progress, size) in state.ripples.iter().rev().flatten() {
                let fade = 1. - progress;
                let radius =
                    (42. - 34. * fade.powi(3)) * size * scale * cat_core::MODEL_SCALE * dpi;
                let radii = (radius, radius * cat_core::ELEV_SIN);
                let center = (x * dpi, y * dpi);
                oval(&mut dst, center, radii, [0., 0., 0., 0.07], fade, 0.);
                oval(
                    &mut dst,
                    center,
                    radii,
                    [0.965, 0.965, 0.953, 1.],
                    fade,
                    (0.5 + 2.5 * fade) * dpi,
                );
            }
            self.draw_cat(&mut dst, viewport, state, scale, dpi);
        }
        if state.show_dot && state.dot_alpha > 0.005 {
            let center = (state.cursor_pos.0 * dpi, state.cursor_pos.1 * dpi);
            let r = dot_style.radius.max(1.) * dpi;
            let mut circle = |radius, color, stroke| {
                oval(
                    &mut dst,
                    center,
                    (radius, radius),
                    color,
                    state.dot_alpha,
                    stroke,
                );
            };
            if state.dot_mode == DotMode::Smart {
                for (factor, alpha) in [(1.875, 0.1), (1.5, 0.18), (1.125, 0.32)] {
                    circle(r * factor, [0.24, 0.24, 0.23, alpha], 0.);
                }
            } else {
                circle(r, dot_style.fill_rgba, 0.);
                let stroke = dot_style.stroke_width * dpi;
                if stroke > 0. {
                    circle(r + stroke * 0.5, dot_style.stroke_rgba, stroke);
                }
            }
        }
    }

    fn draw_cat(
        &mut self,
        dst: &mut PixmapMut<'_>,
        viewport: (f32, f32),
        state: &RenderState,
        scale: f32,
        dpi: f32,
    ) {
        let (image, frame, uv, quality) = if let Some((image, meta)) = &self.atlas {
            let mut uv = meta.resolve_state(state);
            if uv.flip_x {
                std::mem::swap(&mut uv.u0, &mut uv.u1);
            }
            let frame = Frame::External {
                width: meta.frame_width,
                height: meta.frame_height,
            };
            (
                image.as_ref(),
                frame,
                [uv.u0, uv.v0, uv.u1, uv.v1],
                FilterQuality::Nearest,
            )
        } else {
            let (image, frame) = self.rig.render_bgra(state, scale);
            (image, frame, [0., 0., 1., 1.], FilterQuality::Bilinear)
        };
        let ([x, y], [w, h]) = self.safe_area.place(viewport, state, scale, frame);
        let left = (x - w * 0.5) * dpi;
        let top = (y - h * 0.5) * dpi;
        let [u0, v0, u1, v1] = uv;
        if let Some(dest) = Rect::from_xywh(left, top, w * dpi, h * dpi)
            && u0 != u1
            && v0 != v1
        {
            // Map just the selected atlas frame onto the destination rectangle.
            let du = dest.width() / (u1 - u0);
            let dv = dest.height() / (v1 - v0);
            let transform = Transform::from_row(
                du / image.width() as f32,
                0.,
                0.,
                dv / image.height() as f32,
                left - u0 * du,
                top - v0 * dv,
            );
            let paint = Paint {
                shader: Pattern::new(image, SpreadMode::Pad, quality, 1., transform),
                anti_alias: false,
                ..Default::default()
            };
            dst.fill_rect(dest, &paint, Transform::identity(), None);
        }
    }
}

fn oval(
    dst: &mut PixmapMut<'_>,
    (x, y): (f32, f32),
    (rx, ry): (f32, f32),
    [r, g, b, a]: [f32; 4],
    opacity: f32,
    stroke: f32,
) {
    let Some(path) =
        Rect::from_xywh(x - rx, y - ry, 2. * rx, 2. * ry).and_then(PathBuilder::from_oval)
    else {
        return;
    };
    let byte = |x: f32| (x * 255.).round() as u8;
    let mut paint = Paint::default();
    paint.set_color_rgba8(byte(b), byte(g), byte(r), byte(a * opacity));
    if stroke > 0. {
        let style = Stroke {
            width: stroke,
            ..Default::default()
        };
        dst.stroke_path(&path, &paint, &style, Transform::identity(), None);
    } else {
        dst.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SkinAtlas;
    use cat_core::{AnimationSpec, CatWorld, DotMode, SpriteSheetMeta};

    fn state() -> RenderState {
        let mut s = CatWorld::new(Default::default()).snapshot();
        s.has_cursor = true;
        s.show_cat = true;
        s.show_dot = false;
        s
    }

    #[test]
    fn rig_keeps_the_desktop_transparent_and_clears_its_old_frame() {
        let mut r = SoftwareRenderer::new(SkinSource::ProceduralVector);
        let mut bytes = vec![255; 320 * 240 * 4];
        let mut s = state();
        s.cat_pos = (0., 0.);
        r.render(&mut bytes, (320, 240), 1., &s, &DotStyle::default(), 1.);
        let mut visible = 0;
        for (i, p) in bytes.as_chunks::<4>().0.iter().enumerate() {
            assert!(p[..3].iter().all(|&c| c <= p[3]));
            if p[3] != 0 {
                assert!((8..312).contains(&(i % 320)) && (8..232).contains(&(i / 320)));
                visible += 1;
            }
        }
        assert!(visible > 500);
        s.has_cursor = false;
        r.render(&mut bytes, (320, 240), 1., &s, &DotStyle::default(), 1.);
        assert!(bytes.iter().all(|&c| c == 0));
    }

    #[test]
    fn external_frame_is_cropped_flipped_and_premultiplied_in_bgra_order() {
        let mut r = SoftwareRenderer::new(SkinSource::ProceduralVector);
        r.reload_skin(SkinSource::ExternalSprite(SkinAtlas {
            width: 4,
            height: 1,
            rgba: vec![
                0, 255, 0, 255, 0, 255, 0, 255, 255, 0, 0, 128, 0, 0, 255, 255,
            ],
            meta: SpriteSheetMeta {
                sheet_width: 4,
                sheet_height: 1,
                frame_width: 2,
                frame_height: 1,
                animations: [(
                    "idle".to_owned(),
                    AnimationSpec {
                        row: 0,
                        col_start: 0,
                        frames: 2,
                        fps: 1.,
                        flip_x: true,
                        looping: true,
                    },
                )]
                .into(),
            },
        }));
        let mut s = state();
        s.anim_time = 1.;
        s.cat_pos = (10., 10.);
        let mut bytes = vec![0; 40 * 40 * 4];
        r.render(&mut bytes, (40, 40), 2., &s, &DotStyle::default(), 1.);
        let i = (20 * 40 + 18) * 4;
        assert_eq!(&bytes[i..i + 4], &[255, 0, 0, 255]);
        assert_eq!(&bytes[i + 12..i + 16], &[0, 0, 128, 128]);
        assert_eq!(
            bytes.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count(),
            8
        );
    }

    #[test]
    fn marker_and_ripples_stay_at_actual_input_positions() {
        let mut r = SoftwareRenderer::new(SkinSource::ProceduralVector);
        let mut s = state();
        let mut bytes = vec![0; 480 * 320 * 4];
        s.cat_pos = (400., 240.);
        s.cursor_pos = (40., 30.);
        s.dot_mode = DotMode::Always;
        s.show_dot = true;
        s.dot_alpha = 1.;
        s.ripples[1] = Some(((100., 100.), 0.5, 1.));
        let style = DotStyle {
            fill_rgba: [1., 0., 0., 1.],
            ..DotStyle::default()
        };
        r.render(&mut bytes, (480, 320), 1., &s, &style, 1.);
        let i = (30 * 480 + 40) * 4;
        assert_eq!(&bytes[i..i + 4], &[0, 0, 255, 255]);
        assert!(bytes[(100 * 480 + 100) * 4 + 3] > 0);
        assert_eq!(bytes[(135 * 480 + 100) * 4 + 3], 0);
        s.show_cat = false;
        s.dot_mode = DotMode::Smart;
        r.render(&mut bytes, (480, 320), 1., &s, &style, 1.);
        assert!((1..255).contains(&bytes[i + 3]));
        assert_eq!(bytes[(100 * 480 + 100) * 4 + 3], 0);
    }
}
