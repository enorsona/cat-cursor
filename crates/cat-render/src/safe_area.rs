//! Keep the visible sticker inside the work area without moving its logical
//! target, the system pointer, or any click feedback.
use cat_core::{CatAction, RenderState};
use glam::{Vec2, vec2};

use crate::rig::{GROUND_Y, RIG_LOGICAL_SIZE, RIG_TEX_SIZE};

#[derive(Default)]
pub(super) struct SafeArea {
    visible: Option<(Vec2, Vec2)>,
    previous: Option<(f32, Vec2, Vec2)>,
    #[cfg(target_os = "macos")]
    regions: Vec<(Vec2, Vec2)>,
    #[cfg(target_os = "macos")]
    last_anchor: Option<(f32, Vec2, Vec2)>,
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
        #[cfg(target_os = "macos")]
        {
            self.last_anchor = None;
        }
    }

    pub(super) fn set(&mut self, x: f32, y: f32, width: f32, height: f32) {
        #[cfg(target_os = "macos")]
        self.regions.clear();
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
        Self::inset(min, max)
    }

    fn inset(min: Vec2, max: Vec2) -> (Vec2, Vec2) {
        let inset = ((max - min) * 0.1).min(Vec2::splat(8.));
        (min + inset, max - inset)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn set_regions(&mut self, regions: &[[f32; 4]]) {
        self.regions = regions
            .iter()
            .filter_map(|&[x, y, w, h]| {
                let min = vec2(x, y);
                let max = min + vec2(w, h);
                (min.is_finite() && max.is_finite() && min.cmplt(max).all())
                    .then(|| Self::inset(min, max))
            })
            .collect();
    }

    /// Project once for the whole desktop, before clipping to each drawable.
    /// An L-shaped desktop has concave corners where the nearest point can
    /// jump from one edge to the other. Walk via their overlap instead.
    #[cfg(target_os = "macos")]
    fn desktop_anchor(
        &mut self,
        state: &RenderState,
        scale: f32,
        before: Vec2,
        after: Vec2,
    ) -> (Vec2, f32) {
        let pos = Vec2::from(state.cat_pos);
        let fit = self
            .regions
            .iter()
            .map(|&(a, b)| ((b - a) / (before + after)).min_element())
            .fold(0., f32::max)
            .min(scale);
        let rooms = self.regions.iter().filter_map(|&(min, max)| {
            let a = min + before * fit;
            let b = max - after * fit;
            (a.cmple(b + Vec2::splat(0.001)).all()).then_some((a, b.max(a)))
        });
        let project = |point: Vec2| {
            rooms
                .clone()
                .map(|(a, b)| point.clamp(a, b))
                .min_by(|a, b| {
                    a.distance_squared(point)
                        .total_cmp(&b.distance_squared(point))
                })
                .unwrap_or(point)
        };
        let mut anchor = project(pos);
        if self.regions.len() > 1
            && let Some((t, raw, previous)) = self.last_anchor
        {
            let dt = state.total_time - t;
            let budget = raw.distance(pos).max(60. * dt);
            if dt > 0. && dt <= 0.25 && previous.distance(anchor) > budget + 0.001 {
                let from = project(previous);
                let mut waypoint = anchor;
                let mut best = f32::INFINITY;
                for (a, b) in rooms.clone().filter(|&(a, b)| from.clamp(a, b) == from) {
                    for (c, d) in rooms.clone().filter(|&(c, d)| anchor.clamp(c, d) == anchor) {
                        let (lo, hi) = (a.max(c), b.min(d));
                        if lo.cmple(hi).all() {
                            let via = anchor.clamp(lo, hi);
                            let distance = from.distance(via) + via.distance(anchor);
                            if distance < best {
                                best = distance;
                                waypoint = via;
                            }
                        }
                    }
                }
                anchor = from + (waypoint - from).clamp_length_max(budget);
            }
        }
        self.last_anchor = Some((state.total_time, pos, anchor));
        (anchor, fit)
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
        #[cfg(target_os = "macos")]
        if !self.regions.is_empty() {
            let (anchor, fit) = self.desktop_anchor(state, scale, before, after);
            return ((anchor + offset * fit).to_array(), (size * fit).to_array());
        }
        // Preserve aspect ratio on a work area smaller than the requested cat.
        let (min, max) = self.interior(viewport.into());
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

    #[cfg(target_os = "macos")]
    #[test]
    fn crossing_preserves_global_positions_and_only_clamps_outside_edges() {
        let mut area = SafeArea::default();
        area.set_regions(&[
            [0., 25., 1600., 875.],
            [1600., 80., 1440., 900.],
            [0., 80., 3040., 820.],
        ]);
        let mut s = snapshot();
        for (x, y, center) in [
            (0., 0., [48., 55.]),
            (1588., 400., [1588., 400.]),
            (1600., 400., [1600., 400.]),
            (1612., 400., [1612., 400.]),
            (3040., 980., [2992., 950.]),
        ] {
            s.cat_pos = (x, y);
            let frame = Frame::External {
                width: 80,
                height: 44,
            };
            assert_eq!(
                area.place((1440., 900.), &s, 1., frame),
                (center, [80., 44.])
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_diagonal_approach_walks_around_the_inside_corner_without_jumping() {
        let mut area = SafeArea::default();
        area.set_regions(&[
            [0., 0., 1000., 800.],
            [1000., 210., 1600., 800.],
            [0., 210., 2600., 590.],
        ]);
        let mut s = snapshot();
        let mut last: Option<Vec2> = None;
        for step in 0..220 {
            s.cat_pos = (800. + 4. * step as f32, 80. + 1.5 * step as f32);
            s.total_time += 1. / 60.;
            let frame = Frame::External {
                width: 80,
                height: 44,
            };
            let center = Vec2::from(area.place((1000., 800.), &s, 1., frame).0);
            assert!(center.x <= 952.01 || center.y >= 239.99, "{center:?}");
            if let Some(old) = last {
                assert!(old.distance(center) < 4.28, "jump {old:?} -> {center:?}");
            }
            last = Some(center);
        }
        assert!(last.unwrap().x > 1300.);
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

    #[test]
    fn resting_maine_coon_leaves_the_hover_area_clear() {
        use CatAction::{LieDown, Sit, Sleep};
        let viewport = (1440., 900.);
        let side = RIG_TEX_SIZE as usize;
        for scale in [0.5, 1., 2.] {
            for (x, y) in [(720., 450.), (720., 1.), (1., 1.), (1439., 1.)] {
                let mut world = CatWorld::new(PhysicsParams {
                    cat_scale: scale,
                    ..Default::default()
                });
                world.set_follow(cat_core::FollowTuning {
                    keep_distance: 0.,
                    ..Default::default()
                });
                world.coat = cat_core::CatCoat::MaineCoon;
                world.switch_screen(viewport.0, viewport.1, x, y);
                let mut rig = ProceduralCatRig::new();
                let mut area = SafeArea::default();
                for expected in [Sit, LieDown, Sleep] {
                    // Scale and edge clearance change the duration of the backstep.
                    for _ in 0..180 {
                        world.step(1. / 60.);
                        if world.snapshot().action == expected {
                            break;
                        }
                    }
                    let state = world.snapshot();
                    assert_eq!(state.action, expected);
                    let (pixels, frame) = rig.render_scaled(&state, scale);
                    let (center, size) = area.place(viewport, &state, scale, frame);
                    let texel = Vec2::from(size) / side as f32;
                    let origin = Vec2::from(center) - Vec2::from(size) * 0.5 + texel * 0.5;
                    // Bilinear sampling extends one texel from each nonzero sample center.
                    let clearance = vec2(40., 30.) + texel;
                    let mut visible = false;
                    for (i, rgba) in pixels.as_chunks::<4>().0.iter().enumerate() {
                        if rgba[3] == 0 {
                            continue;
                        }
                        visible = true;
                        let p = origin + vec2((i % side) as f32, (i / side) as f32) * texel;
                        assert!(
                            !(p - vec2(x, y)).abs().cmplt(clearance).all(),
                            "{expected:?} at scale {scale} covers cursor ({x}, {y}) at {p:?}"
                        );
                    }
                    assert!(visible);
                }
            }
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
