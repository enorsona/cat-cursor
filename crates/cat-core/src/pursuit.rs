//! Follow the sampled path with a moving paw target. Positions and arc lengths
//! are in screen space, so a vertical and horizontal sweep take similar time.
use std::collections::VecDeque;

use crate::behavior::Personality;
use crate::motion::{Point, ease, keep_offset, smooth};
use crate::{FollowTuning, MovementProfile, PhysicsParams};

#[derive(Debug, Clone)]
pub(crate) struct Pursuit {
    at: Point,
    path: VecDeque<Point>,
    remaining: f32,
    speed: f32,
    heading: Point,
    interest: f32,
    fatigue: f32,
}

impl Default for Pursuit {
    fn default() -> Self {
        Self {
            at: Point::default(),
            path: VecDeque::new(),
            remaining: 0.,
            speed: 0.,
            heading: Point::default(),
            interest: 0.45,
            fatigue: 0.,
        }
    }
}

impl Pursuit {
    /// Keep the cat's disposition when an interaction or a screen change
    /// invalidates the route.
    pub fn reset(&mut self, at: Point) {
        self.at = at;
        self.path.clear();
        self.remaining = 0.;
        self.speed = 0.;
        self.heading = Point::default();
    }

    pub fn record(&mut self, pos: Point) {
        let last = self.path.back().copied().unwrap_or(self.at);
        let delta = pos - last;
        if last == pos {
            return;
        }
        // An out-and-back on the same line cancels the unused end of the leg.
        if !self.path.is_empty() {
            let prev = self.path.iter().rev().nth(1).copied().unwrap_or(self.at);
            let first = last - prev;
            let span = pos - prev;
            if (first.0 * delta.1 - first.1 * delta.0).abs() < 0.6 * span.len().max(first.len()) {
                self.path.pop_back();
                self.remaining -= first.len();
            }
        }
        let tail = self.path.back().copied().unwrap_or(self.at);
        self.remaining += (pos - tail).len();
        self.path.push_back(pos);
        // Shorten old detours after a long scribble, without teleporting the
        // cat or losing the most recent position.
        while self.path.len() > 1 && (self.path.len() > 192 || self.remaining > 2400.) {
            let first = self.path.pop_front().unwrap();
            let next = self.path[0];
            self.remaining +=
                (next - self.at).len() - (first - self.at).len() - (next - first).len();
        }
    }

    pub fn position(&self) -> Point {
        self.at
    }

    pub fn near_end(&self, scale: f32) -> bool {
        self.remaining < 46. * scale
    }

    pub fn active(&self) -> bool {
        self.speed > 0.
    }

    pub fn update_mood(&mut self, dt: f32, asleep: bool, playing: bool, fatigue_rate: f32) {
        let (goal, tau) = if asleep {
            (0.03, 1.4)
        } else if playing {
            (1., 1.7)
        } else {
            (0.28, 4.)
        };
        self.interest += (goal - self.interest) * ease(dt, tau);
        let effort = smooth(200., 650., self.speed) * fatigue_rate.clamp(0., 1.);
        self.fatigue +=
            (effort - self.fatigue) * ease(dt, if effort > self.fatigue { 8. } else { 3. });
    }

    pub fn energy(&self, p: Personality) -> f32 {
        let fatigue_cost = 0.68 - 0.64 * (p.stamina - 0.5);
        (self.interest + 0.6 * (p.curiosity - 0.5) - fatigue_cost * self.fatigue).clamp(0., 1.)
    }

    /// Aim a short distance ahead on ordinary bends. As the unused route
    /// grows longer than the gap, look farther around it. Only replace the
    /// prefix by a chord: never move the guide or discard the destination.
    fn shortcut(&mut self, gap: f32, size: f32) {
        if self.path.len() < 2 {
            return;
        }
        let excess = self.remaining - gap;
        let detour = smooth(0.32 * gap + 12. * size, 0.85 * gap + 45. * size, excess);
        let lead = 18. * size + (self.speed * 0.14).min(100. * size);
        let look = lead + (self.remaining - lead).max(0.) * detour;
        let mut from = self.at;
        let mut skipped = 0.;
        while let Some(&next) = self.path.front() {
            let leg = next - from;
            let length = leg.len();
            if skipped + length >= look || self.path.len() == 1 {
                if skipped == 0. {
                    return;
                }
                let along = (look - skipped).min(length);
                let aim = from + leg * (along / length.max(1e-6));
                if length > along {
                    self.path.push_front(aim);
                }
                self.remaining += (aim - self.at).len() - (skipped + along);
                return;
            }
            skipped += length;
            self.path.pop_front();
            from = next;
        }
    }

    pub fn advance(
        &mut self,
        dt: f32,
        params: &PhysicsParams,
        movement: MovementProfile,
        pointer_speed: f32,
        personality: Personality,
        tuning: FollowTuning,
        yaw: f32,
    ) -> (Point, Point) {
        let before = self.at;
        let drive = self.energy(personality);
        let size = params.cat_scale.sqrt().clamp(0.75, 1.5);
        let limit = movement.run.min(params.max_speed);
        let gap = (self.path.back().copied().unwrap_or(before) - before).len();
        self.shortcut(gap, size);
        if !self.active() && self.remaining < (17. - 10. * drive) * size {
            // Watch nearby movements. A series of tiny wobbles should not
            // accumulate into an imaginary run.
            self.path.clear();
            self.remaining = 0.;
            return (before, Point::default());
        }
        if let Some(&next) = self.path.front() {
            let leg = next - before;
            // Keep forward momentum on gentle curves, brake before reversing.
            if self.active() && leg.len() > 0.05 {
                self.speed *= (self.heading.dot(leg) / leg.len()).clamp(0., 1.);
            }
        }
        let distance = (0.8 * self.remaining + 0.2 * gap) / size;
        let keep = tuning.keep_distance.max(0.);
        let room = (keep - 18. * drive).clamp(0., keep) * smooth(0., 75., pointer_speed);
        // Clear the projected head as well as the paw hotspot. The
        // configured distance stays a real minimum while moving and resting,
        // so pacing slows down before the head reaches the pointer.
        let base = room * size;
        let endpoint = self.path.back().copied().unwrap_or(before);
        let wanted = if keep > 0.01 {
            keep_offset(endpoint - self.at, keep, yaw, params.scale()).len()
        } else {
            0.
        };
        let gap = base.max(wanted);
        let room = gap / size;
        let d = (distance - room).max(0.);
        let pace = d * (1.14 + 1.74 * drive) + (34. + 64. * drive) * smooth(0., 16., d);
        let desired =
            movement.target(personality.pace * size * pace.min(450. + 380. * drive + 0.47 * d));
        let tau = if desired > self.speed {
            0.18 - 0.1 * drive
        } else {
            0.08
        };
        self.speed += (desired - self.speed) * ease(dt, tau);
        // Coast to a walk before planting a hind paw, including after a
        // shortcut suddenly put the cursor within reach.
        self.speed = self.speed.min(limit).min(self.remaining.max(0.) / 0.14);
        let creep = (32. * size).min(0.4 * movement.slow);
        // The configured clearance is a stopping boundary: never let the
        // speed carry the route endpoint past it, and settle to rest there so
        // idle, retreat and sleep can follow.
        let room_left = (self.remaining - gap).max(0.);
        let mut travel = (self.speed * dt)
            .max(room_left.min(creep * dt))
            .min(room_left);
        travel = travel.min(limit * dt);
        if room_left <= 1e-4 {
            self.speed = 0.;
        }
        while let Some(&next) = self.path.front() {
            let leg = next - self.at;
            let length = leg.len();
            if length > travel {
                self.at = self.at + leg * (travel / length);
                self.remaining -= travel;
                break;
            }
            self.at = next;
            self.path.pop_front();
            self.remaining -= length;
            travel = (travel - length).max(0.);
        }
        if self.path.is_empty() {
            self.remaining = 0.;
            self.speed = 0.;
        }
        let delta = self.at - before;
        self.heading = delta * (1. / delta.len().max(1e-6));
        (self.at, delta * (1. / dt))
    }
}
