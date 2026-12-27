use cat_core::{CatAction, ELEV_SIN, RenderState};
use glam::{Vec2, vec2};

use crate::model::Pose;

#[derive(Default)]
pub(super) struct Contacts {
    feet: [Option<Contact>; 4],
    scale: f32,
}

struct Contact {
    anchor: Vec2,
    step: Option<Step>,
}

struct Step {
    phase: f32,
    duration: f32,
    height: f32,
    landing: Vec2,
}

impl Contacts {
    /// Work in the same unprojected XZ floor plane as the controller. A planted
    /// foot keeps its world position until a gait lift or a corrective step.
    pub(super) fn apply(&mut self, s: &RenderState, p: &mut Pose, scale: f32, dt: f32) {
        use CatAction::*;
        if dt <= 0. || self.scale != scale {
            self.feet = Default::default();
            self.scale = scale;
        }
        let grounded = !matches!(
            s.action,
            Roll | Purr360 | SpinFall | Sleep | LieDown | WakeUp
        ) && p.root.y <= 1.2
            && p.root.pitch.cos() > 0.99
            && p.root.roll.cos() > 0.99;
        if !grounded {
            self.feet = Default::default();
            return;
        }

        let floor = |(x, y)| vec2(x, y / ELEV_SIN) / scale;
        let origin = floor(s.cat_pos) + vec2(p.root.x, p.root.z);
        let facing = Vec2::from_angle(-p.root.yaw);
        let velocity = floor(s.cat_vel);
        let speed = velocity.length();
        let threshold = if s.gait == Idle && speed < 14. {
            2.2
        } else {
            9.
        };
        let span = if s.gait == Run { 24. } else { 17. };
        let goals = p.legs.map(|leg| origin + facing.rotate(vec2(leg.x, leg.z)));
        let mut error = [0.; 4];

        for (i, foot) in self.feet.iter_mut().enumerate() {
            let striking = matches!(
                (s.action, i),
                (PawLeft, 0) | (PawRight, 1) | (PawBoth | Stretch, 0 | 1)
            );
            if striking || p.legs[i].y > 0.9 {
                *foot = None;
                continue;
            }
            let contact = foot.get_or_insert(Contact {
                anchor: goals[i],
                step: None,
            });
            let delta = contact.anchor - goals[i];
            // Give depth a smaller weight because it is foreshortened on screen.
            error[i] = delta.x.hypot(delta.y * 0.55);
        }

        // Move the more displaced paw in each pair first. Opposite tie
        // preferences keep diagonal support during a uniform translation.
        for [a, b] in [[0, 1], [3, 2]] {
            let index = if error[a] >= error[b] { a } else { b };
            let distance = error[index];
            if distance <= threshold
                || [a, b]
                    .iter()
                    .any(|&i| self.feet[i].as_ref().is_some_and(|f| f.step.is_some()))
            {
                continue;
            }
            if let Some(foot) = &mut self.feet[index] {
                let duration = (0.17 - speed * 0.0002).clamp(0.09, 0.17);
                foot.step = Some(Step {
                    phase: 0.,
                    duration: if distance > span {
                        0.75 * duration
                    } else {
                        duration
                    },
                    height: (3. + 0.35 * distance).min(9.),
                    landing: goals[index],
                });
            }
        }

        for (i, leg) in p.legs.iter_mut().enumerate() {
            let Some(foot) = &mut self.feet[i] else {
                continue;
            };
            let mut world = foot.anchor;
            if let Some(step) = &mut foot.step {
                step.phase = (step.phase + dt / step.duration).min(1.);
                let u = step.phase;
                // Stop retargeting before touchdown, instead of dragging the
                // landing point along with the body through the whole step.
                if u < 0.65 {
                    let lead = (velocity * (0.6 * step.duration)).clamp_length_max(14.);
                    step.landing = goals[i] + lead;
                }
                world = foot.anchor.lerp(step.landing, super::smooth(u));
                if u >= 1. {
                    foot.anchor = world;
                    foot.step = None;
                } else {
                    let lift = (std::f32::consts::PI * u).sin();
                    leg.y += step.height * lift;
                    leg.curl = leg.curl.max(0.5 * lift);
                }
            }
            // Limit extension when a large cursor jump outruns the step.
            let correction = (world - goals[i]).clamp_length_max(span);
            let local = vec2(facing.x, -facing.y).rotate(correction);
            leg.x += local.x;
            leg.z += local.y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{CatWorld, PhysicsParams};

    const SCALE: f32 = 1.74;
    const DT: f32 = 1. / 60.;

    fn fixture() -> (Contacts, RenderState) {
        let mut feet = Contacts::default();
        let state = CatWorld::new(PhysicsParams::default()).snapshot();
        feet.apply(&state, &mut Pose::default(), SCALE, 0.);
        (feet, state)
    }

    #[test]
    fn contact_corrections_preserve_the_probe_and_backstep_support() {
        let mut world = CatWorld::new(PhysicsParams::default());
        world.set_follow(cat_core::FollowTuning {
            keep_distance: 0.,
            ..Default::default()
        });
        world.push_input(cat_core::GlobalInput::PointerMove { x: 300., y: 300. });
        let mut animator = super::super::Animator::default();
        let mut lifted = [false; 4];
        let mut probed = false;
        for _ in 0..180 {
            world.step(DT);
            let s = world.snapshot();
            let p = animator.update(&s, 1.);
            let Some(progress) = s.retreat_progress else {
                continue;
            };
            let height = p.legs.map(|leg| leg.y);
            if progress == 0. {
                assert_eq!([height[0], height[1], height[3]], [0.; 3]);
                probed |= height[2] > 6. && p.legs[2].z < -20.;
                continue;
            }
            for (seen, y) in lifted.iter_mut().zip(height) {
                *seen |= y > 2.;
            }
            for pair in height.as_chunks::<2>().0 {
                assert!(pair[0] < 1. || pair[1] < 1., "{progress}: {height:?}");
            }
        }
        assert!(probed);
        assert!(lifted.into_iter().all(|leg| leg));
    }

    #[test]
    fn planted_feet_hold_their_floor_position_during_a_small_turn() {
        let (mut feet, mut s) = fixture();
        s.cat_pos = (0.5 * SCALE, 0.4 * SCALE * ELEV_SIN);
        let mut p = Pose::default();
        p.root.yaw = 0.035;
        feet.apply(&s, &mut p, SCALE, DT);
        let facing = Vec2::from_angle(-p.root.yaw);
        for (leg, start) in p.legs.iter().zip(Pose::default().legs) {
            let world = vec2(0.5, 0.4) + facing.rotate(vec2(leg.x, leg.z));
            assert!(world.distance(vec2(start.x, start.z)) < 0.001);
            assert_eq!(leg.y, 0.);
        }
    }

    #[test]
    fn a_step_releases_and_replants_one_paw_per_pair() {
        let (mut feet, mut s) = fixture();
        s.cat_pos.0 = 8. * SCALE;
        let mut lifted = [false; 4];
        for _ in 0..30 {
            let mut p = Pose::default();
            feet.apply(&s, &mut p, SCALE, DT);
            for pair in p.legs.as_chunks::<2>().0 {
                assert!(pair[0].y == 0. || pair[1].y == 0.);
            }
            for (seen, leg) in lifted.iter_mut().zip(p.legs) {
                *seen |= leg.y > 2.;
            }
        }
        assert!(lifted.into_iter().all(|v| v));
        let mut p = Pose::default();
        feet.apply(&s, &mut p, SCALE, DT);
        for (leg, start) in p.legs.iter().zip(Pose::default().legs) {
            assert!((leg.x - start.x).abs() < 0.001 && leg.y == 0.);
        }
    }

    #[test]
    fn airborne_and_striking_paws_are_not_pinned() {
        let (mut feet, mut s) = fixture();
        s.action = CatAction::PawLeft;
        let mut p = Pose::default();
        p.legs[0].z = 40.;
        p.legs[3].y = 5.;
        p.legs[3].z = -4.;
        feet.apply(&s, &mut p, SCALE, DT);
        assert_eq!((p.legs[0].z, p.legs[3].z), (40., -4.));
        s.action = CatAction::Roll;
        s.cat_pos.0 += SCALE;
        let mut p = Pose::default();
        feet.apply(&s, &mut p, SCALE, DT);
        assert_eq!(p.legs[0].x, 10.);
    }

    #[test]
    fn reset_drops_old_anchors_and_pending_steps() {
        let (mut feet, mut s) = fixture();
        s.cat_pos.0 = 12. * SCALE;
        feet.apply(&s, &mut Pose::default(), SCALE, DT);
        s.cat_pos.0 += 250. * SCALE;
        for dt in [0., DT] {
            let mut p = Pose::default();
            feet.apply(&s, &mut p, SCALE, dt);
            for (leg, start) in p.legs.iter().zip(Pose::default().legs) {
                assert_eq!((leg.x, leg.y), (start.x, 0.));
            }
        }
    }
}
