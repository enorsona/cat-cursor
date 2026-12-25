//! Keep the visible sticker inside the work area without moving its logical
//! target, the system pointer, or any click feedback.
use cat_core::{CatAction, RenderState};
use glam::{Vec2, vec2};

use crate::rig::{GROUND_Y, RIG_LOGICAL_SIZE, RIG_TEX_SIZE};

#[derive(Default)]
pub(super) struct SafeArea {
    visible: Option<(Vec2, Vec2)>,
    previous: Option<(f32, Vec2, Vec2)>,
}

#[derive(Clone, Copy)]
pub(super) enum Frame {
    /// Inclusive first and exclusive end texels enclosing all nonzero alpha.
    Rig {
        first: [usize; 2],
        end: [usize; 2],
    },
    External {
        width: u32,
        height: u32,
    },
}

impl SafeArea {
    pub(super) fn reset_motion(&mut self) {
        self.previous = None;
    }

    pub(super) fn set(&mut self, x: f32, y: f32, width: f32, height: f32) {
        let origin = vec2(x, y);
        let size = vec2(width, height);
        self.visible = (origin.is_finite() && size.is_finite() && size.min_element() > 0.)
            .then_some((origin, origin + size));
    }

    fn interior(&self, viewport: Vec2) -> (Vec2, Vec2) {
        let (min, max) = self
            .visible
            .map(|(a, b)| (a.max(Vec2::ZERO), b.min(viewport)))
            .filter(|(a, b)| a.cmplt(*b).all())
            .unwrap_or((Vec2::ZERO, viewport));
        let inset = ((max - min) * 0.1).min(Vec2::splat(8.));
        (min + inset, max - inset)
    }

    /// Extents to the left/top and right/bottom of the ground anchor.
    /// Reserve room for breathing and ear flicks, less for a sleeping cat.
    /// An expanding effect must fit immediately. Ease back as it fades.
    fn rig_extents(&mut self, s: &RenderState, first: [usize; 2], end: [usize; 2]) -> (Vec2, Vec2) {
        let pivot = vec2(RIG_LOGICAL_SIZE * 0.5, GROUND_Y);
        let texel = RIG_LOGICAL_SIZE / RIG_TEX_SIZE as f32;
        let point = |[x, y]: [usize; 2]| vec2(x as f32, y as f32) * texel;
        let top = if matches!(s.action, CatAction::Sleep | CatAction::Roll) {
            82.
        } else {
            114.
        };
        // Bilinear filtering extends beyond the last opaque texel by half a sample.
        let actual_before = pivot - point(first) + texel * 0.5;
        let actual_after = point(end) - pivot + texel * 0.5;
        let mut before = actual_before.max(vec2(48., top));
        let mut after = actual_after.max(vec2(48., 24.));
        if let Some((time, a, b)) = self.previous {
            let dt = s.total_time - time;
            if dt > 0. && dt <= 0.25 {
                let retain = (-dt / 0.22).exp();
                before = actual_before.max(before.lerp(a, retain));
                after = actual_after.max(after.lerp(b, retain));
            }
        }
        self.previous = Some((s.total_time, before, after));
        (before, after)
    }

    pub(super) fn place(
        &mut self,
        viewport: (f32, f32),
        state: &RenderState,
        scale: f32,
        frame: Frame,
    ) -> ([f32; 2], [f32; 2]) {
        let (min, max) = self.interior(viewport.into());
        let (size, offset, before, after) = match frame {
            Frame::Rig { first, end } => {
                let (before, after) = self.rig_extents(state, first, end);
                let offset = vec2(0., RIG_LOGICAL_SIZE * 0.5 - GROUND_Y);
                (Vec2::splat(RIG_LOGICAL_SIZE), offset, before, after)
            }
            Frame::External { width, height } => {
                self.previous = None;
                let size = vec2(width as f32, height as f32).max(Vec2::ONE);
                (size, Vec2::ZERO, size * 0.5, size * 0.5)
            }
        };
        // Preserve aspect ratio on a work area smaller than the requested cat.
        let fit = ((max - min) / (before + after)).min_element().min(scale);
        let anchor = Vec2::from(state.cat_pos)
            .max(min + before * fit)
            .min(max - after * fit);
        ((anchor + offset * fit).to_array(), (size * fit).to_array())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::{ProceduralCatRig, RIG_TEX_SIZE};
    use cat_core::{CatAction, CatWorld, PhysicsParams};
    use std::f32::consts::{PI, TAU};

    fn snapshot() -> RenderState {
        CatWorld::new(PhysicsParams::default()).snapshot()
    }

    #[test]
    fn external_frames_respect_visible_work_area_and_keep_aspect() {
        let mut area = SafeArea::default();
        area.set(24., 37., 1100., 700.);
        let frame = || Frame::External {
            width: 80,
            height: 44,
        };
        let mut s = snapshot();
        let viewport = (1200., 800.);
        s.cat_pos = (600., 400.);
        assert_eq!(
            area.place(viewport, &s, 2., frame()),
            ([600., 400.], [160., 88.])
        );
        s.cat_pos = (-45., -24.);
        assert_eq!(
            area.place(viewport, &s, 1., frame()),
            ([72., 67.], [80., 44.])
        );
        s.cat_pos = (1200., 800.);
        assert_eq!(
            area.place(viewport, &s, 1., frame()),
            ([1076., 707.], [80., 44.])
        );
        area.set(-20., -20., 2000., 2000.);
        assert_eq!(area.place(viewport, &s, 1., frame()).0, [1152., 770.]);
        for area_size in [0., -1., f32::NAN] {
            area.set(20., 40., area_size, 600.);
            assert_eq!(area.place(viewport, &s, 1., frame()).0, [1152., 770.]);
        }
        let (center, size) = area.place((12., 7.), &s, 3., frame());
        assert!(size[0] > 0. && size[1] > 0.);
        assert!((size[0] / size[1] - 80. / 44.).abs() < 1e-5);
        for i in 0..2 {
            assert!(center[i] - size[i] * 0.5 >= 0.);
            assert!(center[i] + size[i] * 0.5 <= [12., 7.][i]);
        }
    }

    #[test]
    fn idle_clearance_is_stable_and_sleep_releases_excess_space() {
        let mut area = SafeArea::default();
        let mut s = snapshot();
        let viewport = (1200., 800.);
        let frame = |y| Frame::Rig {
            first: [130, y],
            end: [308, 345],
        };
        s.cat_pos = (600., 400.);
        let half = RIG_LOGICAL_SIZE * 0.5;
        assert_eq!(
            area.place(viewport, &s, 1., frame(127)),
            ([600., 400. + half - GROUND_Y], [RIG_LOGICAL_SIZE; 2])
        );
        s.cat_pos.1 = 0.;
        let mut top =
            |s: &RenderState, y| area.place(viewport, s, 1., frame(y)).0[1] + GROUND_Y - half;
        let standing = top(&s, 126);
        assert!(standing >= 109.);
        s.total_time += 0.05;
        assert_eq!(standing, top(&s, 130));
        s.action = CatAction::Sleep;
        s.total_time += 0.05;
        let lowering = top(&s, 190);
        assert!(lowering < standing && lowering > standing - 10.);
        for _ in 0..60 {
            s.total_time += 0.05;
            top(&s, 185);
        }
        assert!(top(&s, 185) < 98.);
    }

    #[test]
    fn display_switch_clears_old_pose_and_extents_but_keeps_the_new_work_area() {
        let viewport = (1280., 720.);
        let mut area = SafeArea::default();
        let mut rig = ProceduralCatRig::new();
        let mut s = snapshot();
        s.action = CatAction::Meow;
        s.action_progress = 0.45;
        s.cat_pos = (1., 0.);
        let (_, frame) = rig.render_scaled(&s, 1.);
        area.place(viewport, &s, 1., frame);
        s.action = CatAction::Sleep;
        s.total_time += 0.016;
        s.cat_pos = (1200., 1.);
        area.set(0., 32., 1280., 650.);
        area.reset_motion();
        rig.reset_motion();
        let (pixels, frame) = rig.render_scaled(&s, 1.);
        assert_eq!(pixels, ProceduralCatRig::new().render_frame(&s));
        let (center, _) = area.place(viewport, &s, 1., frame);
        let pivot = center[1] + GROUND_Y - RIG_LOGICAL_SIZE * 0.5;
        assert!((122.0..=136.0).contains(&pivot), "ground at {pivot}");
    }

    #[test]
    fn actual_sticker_and_effects_clear_all_four_corners() {
        for coat in [cat_core::CatCoat::Black, cat_core::CatCoat::MaineCoon] {
            check_corners(coat);
        }
    }

    fn check_corners(coat: cat_core::CatCoat) {
        use CatAction::*;
        let mut s = snapshot();
        s.coat = coat;
        for (i, action) in [
            Idle, Walk, Run, Sit, Loading, LieDown, Sleep, WakeUp, PawLeft, PawRight, PawBoth,
            SpinFall, Purr360, Stretch, Meow, Roll,
        ]
        .into_iter()
        .enumerate()
        {
            s.action = action;
            s.action_progress = if action == SpinFall { 0.74 } else { 0.42 };
            s.roll_angle = TAU * s.action_progress;
            s.gait_phase = TAU * s.action_progress;
            s.yaw = i as f32 * PI * 0.25;
            let mut rig = ProceduralCatRig::new();
            let (bytes, frame) = rig.render_scaled(&s, 1.);
            let side = RIG_TEX_SIZE as usize;
            let mut first = [side; 2];
            let mut end = [0; 2];
            for (j, rgba) in bytes.as_chunks::<4>().0.iter().enumerate() {
                if rgba[3] != 0 {
                    first[0] = first[0].min(j % side);
                    first[1] = first[1].min(j / side);
                    end[0] = end[0].max(j % side + 1);
                    end[1] = end[1].max(j / side + 1);
                }
            }
            assert!(
                first[0] > 0 && first[1] > 0 && end[0] < side && end[1] < side,
                "{action:?} touches texture edge"
            );
            for (w, h) in [(1400., 900.), (260., 195.)] {
                let mut area = SafeArea::default();
                area.set(15., 30., w - 30., h - 52.);
                for scale in [0.35, 1., 3.] {
                    for point in [(0., 0.), (w, 0.), (0., h), (w, h)] {
                        s.cat_pos = point;
                        let (center, size) = area.place((w, h), &s, scale, frame);
                        assert_eq!(size[0], size[1]);
                        for axis in 0..2 {
                            let project = |v: usize| {
                                center[axis] + (v as f32 / side as f32 - 0.5) * size[axis]
                            };
                            assert!(
                                project(first[axis]) >= [23., 38.][axis] - 0.001,
                                "{action:?} top/left, {point:?} scale {scale}"
                            );
                            assert!(
                                project(end[axis]) <= [w - 23., h - 30.][axis] + 0.001,
                                "{action:?} bottom/right, {point:?} scale {scale}"
                            );
                        }
                    }
                }
            }
        }
    }
}
