//! Follow the pointer on the projected floor. Yaw is measured clockwise from
//! screen right. The origin is between the feet, not at the sprite centre.
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::ops::{Add, Mul, Sub};

use crate::{
    CatAction, ELEV_COS, ELEV_SIN, MODEL_SCALE, MovementMode, MovementProfile, PAW_REACH,
    PhysicsParams,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Point(pub f32, pub f32);

impl Add for Point {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0, self.1 + rhs.1)
    }
}

impl Sub for Point {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0, self.1 - rhs.1)
    }
}

impl Mul<f32> for Point {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self(self.0 * rhs, self.1 * rhs)
    }
}

impl Point {
    pub fn tuple(self) -> (f32, f32) {
        (self.0, self.1)
    }

    pub fn len(self) -> f32 {
        self.0.hypot(self.1)
    }

    pub fn dot(self, rhs: Self) -> f32 {
        self.0 * rhs.0 + self.1 * rhs.1
    }

    pub fn limited(self, max: f32) -> Self {
        let len = self.len();
        if len > max { self * (max / len) } else { self }
    }

    pub fn floor(self, scale: f32) -> Self {
        Self(self.0 / scale, self.1 / (scale * ELEV_SIN))
    }

    fn screen(self, scale: f32) -> Self {
        Self(self.0 * scale, self.1 * scale * ELEV_SIN)
    }

    fn heading(angle: f32) -> Self {
        Self(angle.cos(), angle.sin())
    }

    fn left(self) -> Self {
        Self(self.1, -self.0)
    }

    fn angle(self) -> f32 {
        self.1.atan2(self.0)
    }
}

fn wrap(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

pub(crate) fn smooth(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn ease(dt: f32, tau: f32) -> f32 {
    1. - (-dt / tau).exp()
}

impl PhysicsParams {
    pub(crate) fn scale(&self) -> f32 {
        MODEL_SCALE * self.cat_scale.clamp(0.35, 3.0)
    }
}

/// A short backwards walk, anchored to the original hover position.
/// Lock the side once chosen, even when the cat changes posture.
#[derive(Clone, Debug)]
struct Retreat {
    cursor: Point,
    from: Point,
    heading: f32,
    side: f32,
    give_way_scale: f32,
    bounds: Option<Point>,
    elapsed: f32,
    progress: f32,
    duration: f32,
    strides: f32,
    stride_scale: f32,
}

impl Retreat {
    const PROBE: f32 = 0.24;
    const RAMP: f32 = 0.16;

    fn probe(&self) -> f32 {
        let t = self.elapsed / Self::PROBE;
        t.min(1.) * (1. - smooth(1., 1.5, t))
    }

    // Integrate a short acceleration, an unhurried walk and a matching
    // deceleration. Footfalls use this same distance, not a separate timer.
    fn distance_fraction(t: f32) -> f32 {
        let ramp = Self::RAMP;
        let area = if t < ramp {
            0.5 * t * t / ramp
        } else if t > 1. - ramp {
            1. - ramp - 0.5 * (1. - t).powi(2) / ramp
        } else {
            t - 0.5 * ramp
        };
        area / (1. - ramp)
    }

    fn destination(&self, scale: f32) -> Point {
        let size = scale / MODEL_SCALE;
        let off = self.give_way_scale.max(0.);
        // Reserve a tooltip-sized strip, plus the projected face. Rendering
        // enforces the exact visible outline against the OS work area.
        let mut point = self.cursor
            + Point(
                self.side * (76. + 62. * size) * off,
                (-10. - 16. * size) * off,
            );
        if let Some(bounds) = self.bounds {
            let margin = (26. * size).min(bounds.1 * 0.5);
            point.1 = point.1.clamp(margin, bounds.1 - margin);
        }
        point
    }

    fn facing(&self) -> f32 {
        if self.side > 0. {
            3. * FRAC_PI_4
        } else {
            FRAC_PI_4
        }
    }
}

// The rendered head sits above and slightly behind the paw hotspot. These
// approximate the procedural rig's idle/walk projection (in model units,
// multiplied by the same scale as `Motion::reach`) and enclose the head plus
// ears, including the outline.
const HEAD_FORWARD: f32 = 25.;
const HEAD_HEIGHT: f32 = 52.;
const HEAD_RADIUS: f32 = 38.;

/// Screen offset of the projected head centre from the paw hotspot, and the
/// radius of a circle enclosing the head and ears.
pub(crate) fn head_from_hotspot(yaw: f32, scale: f32) -> (Point, f32) {
    let dir = Point::heading(yaw);
    let offset = Point(
        (HEAD_FORWARD - PAW_REACH) * dir.0 * scale,
        ((HEAD_FORWARD - PAW_REACH) * dir.1 * ELEV_SIN - HEAD_HEIGHT * ELEV_COS) * scale,
    );
    (offset, HEAD_RADIUS * scale)
}

/// Offset from the pointer to the paw hotspot target. `u` points from the
/// cat towards the pointer and is normalized here. Both the hotspot and the
/// projected head/ears stay at least `keep` away from the pointer.
pub(crate) fn keep_offset(u: Point, keep: f32, yaw: f32, scale: f32) -> Point {
    if !(keep > 0.01) {
        return Point::default();
    }
    let length = u.len();
    if length <= 1e-4 {
        return Point::default();
    }
    let u = u * (1. / length);
    let (head, radius) = head_from_hotspot(yaw, scale);
    let goal = keep + radius;
    let along = head.dot(u);
    let perpendicular = (head - u * along).len();
    let reach = if perpendicular >= goal {
        0.
    } else {
        (goal * goal - perpendicular * perpendicular).sqrt()
    };
    let gap = keep.max(along + reach);
    u * -gap
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    pub pos: Point,
    pub velocity: Point,
    pub yaw: f32,
    pub bounds: Option<Point>,
    pub gaze: Point,
    pub head_yaw: f32,
    pub bank: f32,
    pub pitch: f32,
    pub tail: f32,
    pub lift: f32,
    pub gait: CatAction,
    pub movement: MovementProfile,
    pub turn_radius: Option<f32>,
    pub mode: MovementMode,
    pub phase: f32,
    pub stride: f32,
    pub frozen: bool,
    scale: f32,
    aim: Point,
    desired_yaw: f32,
    turn_speed: f32,
    turn: Option<(f32, f32)>,
    tail_speed: f32,
    air: f32,
    speed: f32,
    run_time: f32,
    slow_time: f32,
    backing: f32,
    reversing: bool,
    sidestep: f32,
    hold: f32,
    center: Point,
    dash_speed: Option<f32>,
    retreat: Option<Retreat>,
}

impl Motion {
    pub fn start(&mut self, target: Point, scale: f32) {
        self.aim = target;
        self.scale = scale;
        self.yaw = self.edge_heading(target, scale, 3.0 * FRAC_PI_4);
        self.desired_yaw = self.yaw;
        self.pos = target - self.reach(scale);
        self.stride = 1.0;
    }

    pub fn rescale(&mut self, scale: f32) {
        if self.scale != scale && self.scale > 0. {
            self.pos = if let Some(rest) = &self.retreat {
                self.pos + (rest.destination(scale) - rest.destination(self.scale)) * rest.progress
            } else {
                self.pos + self.reach(self.scale - scale)
            };
            self.scale = scale;
        }
    }

    fn reach(&self, scale: f32) -> Point {
        (Point::heading(self.yaw) * PAW_REACH).screen(scale)
    }

    /// Current paw target on screen, used to keep a stop-out gap in direct follow.
    pub fn hotspot(&self, scale: f32) -> Point {
        self.pos + self.reach(scale)
    }

    pub fn miss(&self, target: Point, scale: f32) -> f32 {
        (target - self.pos - self.reach(scale)).len()
    }

    pub fn correction(&self, target: Point, scale: f32, side: f32) -> Point {
        let dir = Point::heading(self.yaw);
        let to = (target - self.pos).floor(scale);
        Point(to.dot(dir.left()) - side, to.dot(dir) - PAW_REACH).limited(26.0)
    }

    pub fn dash_to_target(&mut self) {
        self.retreat = None;
        self.dash_speed = Some(0.);
    }

    pub fn delay_strike(&self, target: Point, scale: f32) -> bool {
        self.dash_speed
            .is_some_and(|speed| self.miss(target, scale) > 0.07 * speed)
    }

    pub fn cancel_turn(&mut self) {
        self.turn = None;
    }

    /// Plant the feet and return the current paw target, so resuming the
    /// chase starts from here without replaying any part of the old route.
    pub fn plant(&mut self) -> Point {
        self.retreat = None;
        self.turn = None;
        self.turn_speed = 0.;
        self.desired_yaw = self.yaw;
        self.hold = 0.;
        self.backing = 0.;
        self.reversing = false;
        self.aim = self.pos + self.reach(self.scale);
        self.aim
    }

    // A planted animal can still pivot at walking pace. Use the measured
    // speed of the last step, never the (possibly much faster) cursor.
    fn turn_limit(&self, params: &PhysicsParams) -> Option<f32> {
        let radius = self.turn_radius?;
        let speed = self
            .velocity
            .len()
            .max(self.movement.slow)
            .min(self.movement.run)
            .min(params.max_speed);
        Some((speed / radius).min(17.))
    }

    pub fn roll_turn(&mut self) {
        if self.speed < 20. && self.dash_speed.is_none() && !self.resting() {
            self.turn = Some((
                FRAC_PI_2 - 65f32.to_radians() * self.yaw.cos().signum(),
                260. / PAW_REACH,
            ));
        }
    }

    pub fn settled(&self) -> bool {
        self.turn.is_none() && self.dash_speed.is_none() && self.gait == CatAction::Idle
    }

    /// Turn in place to a viewer-facing diagonal once the cat is resting.
    pub fn turn_to_viewer(&mut self, target: Point, scale: f32) {
        let facing = self.yaw - FRAC_PI_2;
        let preferred = if (0.5..1.35).contains(&facing) {
            self.yaw
        } else {
            let left = FRAC_PI_2 + 7. * PI / 20.;
            let front = 3. * FRAC_PI_4;
            if wrap(left - self.yaw).abs() < wrap(front - self.yaw).abs() {
                left
            } else {
                front
            }
        };
        let best = self.edge_heading(target, scale, preferred);
        if wrap(best - self.yaw).abs() > 0.25 {
            self.turn = Some((best, 95. / PAW_REACH));
        }
    }

    /// As reversals build up, stop chasing each end of the gesture.
    pub fn steady(&mut self, center: Option<Point>, dt: f32) -> f32 {
        let weight = if let Some(point) = center {
            if self.hold < 0.02 {
                self.center = point;
            }
            self.center = self.center + (point - self.center) * ease(dt, 0.1);
            1.
        } else {
            0.
        };
        self.hold += (weight - self.hold) * ease(dt, 0.05);
        if self.hold < 0.003 {
            self.hold = 0.;
        }
        self.hold
    }

    pub fn steady_target(&self, pos: Point) -> Point {
        pos + (self.center - pos) * self.hold
    }

    /// Steer the snout towards the edge so the body stays further inside.
    /// Leave the true pointer, IK target and final sprite clipping untouched.
    fn edge_heading(&self, target: Point, scale: f32, heading: f32) -> f32 {
        let Some(size) = self.bounds else {
            return heading;
        };
        let reach = PAW_REACH * scale;
        let side = target.0.min(size.0 - target.0) / reach;
        let top = target.1 / (reach * ELEV_SIN);
        if side >= 1.6 && top >= 1.7 {
            return heading;
        }
        // Project onto the unit circle, not a box: normalizing two clipped
        // components would turn the cat again every frame near corners.
        let inward = if target.0 > size.0 * 0.5 { -1. } else { 1. };
        let (mut y, mut x) = heading.sin_cos();
        let max_x = (side - 0.6).max(-0.6);
        let max_y = (top - 0.7).max(-0.7);
        x *= inward;
        if x > max_x {
            x = max_x;
            y = (1. - x * x).sqrt().copysign(y);
        }
        if y > max_y {
            y = max_y;
            x = (1. - y * y).sqrt().copysign(x);
            if x > max_x {
                x = -x.abs();
            }
        }
        y.atan2(x * inward)
    }

    pub fn resting(&self) -> bool {
        self.retreat.is_some()
    }

    pub fn retreat_pose(&self) -> (f32, Option<f32>) {
        match &self.retreat {
            Some(r) if r.progress < 1. => (r.probe(), Some(r.progress)),
            _ => (0., None),
        }
    }

    pub fn leave_rest(&mut self, cursor: Point) -> Option<Point> {
        if (cursor - self.retreat.as_ref()?.cursor).len() <= 10. {
            return None;
        }
        self.retreat = None;
        self.aim = self.pos + self.reach(self.scale);
        Some(self.aim)
    }

    pub fn step_aside(&mut self, cursor: Point, scale: f32, max_speed: f32, give_way_scale: f32) {
        let give_way_scale = give_way_scale.clamp(0., 3.);
        let space = (56. + 125. * scale / MODEL_SCALE) * give_way_scale;
        let mut side = if self.pos.0 < cursor.0 { -1. } else { 1. };
        if let Some(bounds) = self.bounds {
            let left = cursor.0;
            let right = bounds.0 - cursor.0;
            if (if side < 0. { left } else { right }) < space {
                side = if left > right { -1. } else { 1. };
            }
        }
        let mut rest = Retreat {
            cursor,
            from: self.pos,
            heading: self.yaw,
            side,
            give_way_scale,
            bounds: self.bounds,
            elapsed: 0.,
            progress: 0.,
            duration: 0.,
            strides: 0.,
            stride_scale: 1.,
        };
        let route = rest.destination(scale) - self.pos;
        // A normal walk covers 40 model units at 2.4 cycles/sec. Back up
        // with shorter steps. A small pet still has a fixed tooltip to clear.
        let speed = (32. * 2.05 * MODEL_SCALE * (scale / MODEL_SCALE).sqrt())
            .min(self.movement.reverse.min(max_speed) * (1. - Retreat::RAMP));
        rest.duration = (route.len() / speed).max(0.52);
        let cycles = route.floor(scale).len() / 32.;
        rest.strides = cycles.min(rest.duration * 2.2).round().max(1.);
        rest.stride_scale = (cycles / rest.strides).clamp(1., 1.5);
        self.retreat = Some(rest);
        self.backing = 0.;
        self.reversing = false;
        self.turn = None;
        self.turn_speed = 0.;
    }

    fn step_back(
        &mut self,
        dt: f32,
        target: Point,
        striking: bool,
        limit: f32,
        turn_limit: Option<f32>,
    ) {
        let rest = self.retreat.as_mut().unwrap();
        let end = rest.destination(self.scale);
        if striking {
            let reach = (Point::heading(self.yaw) * PAW_REACH).screen(self.scale);
            let goal = target - reach;
            let delta = goal - self.pos;
            if delta.len() <= limit * dt {
                self.pos = goal;
                self.retreat = None;
            } else {
                self.pos = self.pos + delta.limited(limit * dt);
            }
        } else {
            // A slower skin can be loaded while a paw is in the air. Stretch
            // the remaining time without jumping back to an earlier pose.
            let duration = (end - rest.from).len() / (limit * (1. - Retreat::RAMP));
            if duration > rest.duration && rest.progress < 1. {
                if rest.elapsed > Retreat::PROBE {
                    rest.elapsed = Retreat::PROBE
                        + (rest.elapsed - Retreat::PROBE) * (duration / rest.duration);
                }
                rest.duration = duration;
            }
            rest.elapsed += dt;
            let t = ((rest.elapsed - Retreat::PROBE) / rest.duration).clamp(0., 1.);
            rest.progress = Retreat::distance_fraction(t);
            self.pos = rest.from + (end - rest.from) * rest.progress;
            let turn = smooth(0., 0.65, rest.elapsed / (Retreat::PROBE + rest.duration));
            let goal = wrap(rest.heading + wrap(rest.facing() - rest.heading) * turn);
            self.yaw = if let Some(rate) = turn_limit {
                let step = rate * dt;
                wrap(self.yaw + wrap(goal - self.yaw).clamp(-step, step))
            } else {
                goal
            };
            self.desired_yaw = self.yaw;
        }
    }

    pub fn update(
        &mut self,
        dt: f32,
        params: &PhysicsParams,
        target: Point,
        velocity: Point,
        focus: Point,
        action: CatAction,
        back_off: bool,
    ) {
        let scale = params.scale();
        // Config reload may replace params directly rather than calling set_scale.
        self.rescale(scale);
        let previous = self.pos;
        let turn_limit = self.turn_limit(params);
        let previous_vel = self.velocity.floor(scale);
        let input_vel = velocity.floor(scale);
        let retreating = self.resting() && !action.is_striking();
        let limit = params.max_speed.min(if retreating {
            self.movement.reverse
        } else {
            self.movement.run
        });
        if self.resting() {
            self.step_back(dt, target, action.is_striking(), limit, turn_limit);
        } else if self.frozen {
            self.turn_speed *= (-dt / 0.05).exp();
            self.dash_speed = None;
            self.turn = None;
        } else {
            // Small integration steps keep the damped turn stable even at 20 fps.
            let steps = (dt / 0.006).ceil().max(1.) as u32;
            for i in 1..=steps {
                let goal = self.aim + (target - self.aim) * (i as f32 / steps as f32);
                self.follow(
                    dt / steps as f32,
                    params,
                    goal,
                    input_vel,
                    turn_limit,
                    back_off,
                );
            }
        }
        // This final screen-space bound also covers turning, drag, wheel,
        // shake recovery and returning from a hover, regardless of scale.
        let delta = self.pos - previous;
        // Slow turns can leave the target behind for several steps. Let the
        // feet back up, then accelerate as they come around to the new path.
        let limit = if turn_limit.is_some() && !retreating {
            let step = delta.floor(scale);
            let forward = Point::heading(self.yaw).dot(step) / step.len().max(1e-6);
            let reverse = self.movement.reverse.min(limit);
            reverse + (limit - reverse) * smooth(0., 0.8, forward)
        } else {
            limit
        };
        // Backing away from a pointer that is closer than the configured
        // spacing uses the skin's reverse speed instead of sprinting.
        let limit = if back_off && !retreating {
            limit.min(self.movement.reverse)
        } else {
            limit
        };
        if delta.len() > limit * dt {
            // Leave one coordinate ULP for the rounded vector addition.
            let margin = self.pos.len().max(previous.len()) * f32::EPSILON;
            self.pos = previous + delta.limited((limit * dt - margin).max(0.));
        }
        self.aim = target;
        self.velocity = (self.pos - previous) * (1. / dt);
        let speed = self.velocity.len();
        self.mode = if retreating && self.retreat_pose().1.is_some() {
            MovementMode::Reverse
        } else if speed < 0.01 {
            MovementMode::Idle
        } else if speed <= self.movement.slow {
            MovementMode::Slow
        } else if speed <= self.movement.brisk {
            MovementMode::Brisk
        } else {
            MovementMode::Run
        };
        let v = self.velocity.floor(scale);
        let dir = Point::heading(self.yaw);
        let forward = dir.dot(v);
        let lateral = dir.left().dot(v);
        self.speed += (forward.hypot(0.45 * lateral) - self.speed) * ease(dt, 0.045);
        self.step_gait(dt, params, forward, action);

        // Keep body, ears, tail and head on separate time scales.
        let tracking = matches!(action, CatAction::Idle | CatAction::Walk | CatAction::Run)
            || action.is_striking();
        let bank = if tracking {
            (self.turn_speed * 0.025).clamp(-0.25, 0.25)
        } else {
            0.
        };
        self.bank += (bank - self.bank) * ease(dt, 0.07);
        let accel = (v - previous_vel).dot(dir) / dt;
        let pitch = if tracking {
            (accel * 0.00007).clamp(-0.14, 0.14)
        } else {
            0.
        };
        self.pitch += (pitch - self.pitch) * ease(dt, 0.06);
        let sway = if tracking {
            self.turn_speed.clamp(-9., 9.) * 0.075
        } else {
            0.
        };
        for _ in 0..4 {
            self.tail_speed += ((sway - self.tail) * 210. - self.tail_speed * 13.) * dt * 0.25;
            self.tail += self.tail_speed * dt * 0.25;
        }
        // The paws follow the route while the eyes track the live pointer.
        let look = (focus - self.pos).floor(scale);
        let gaze = if tracking && look.len() > PAW_REACH * 0.5 {
            let angle = wrap(self.yaw - look.angle());
            Point(
                angle,
                ((look.len() - PAW_REACH) / PAW_REACH).clamp(-0.6, 0.)
                    - if action.is_striking() { 0.35 } else { 0. },
            )
        } else {
            Point::default()
        };
        let head = gaze.0.clamp(-0.85, 0.85) * if gaze.0.abs() > 2.6 { 0.24 } else { 0.8 };
        if let Some(rate) = turn_limit {
            let step = 1.5 * rate * dt;
            self.head_yaw += ((head - self.head_yaw) * ease(dt, 0.14)).clamp(-step, step);
        } else {
            self.head_yaw += (head - self.head_yaw) * ease(dt, 0.055);
        }
        self.gaze = self.gaze
            + (Point((1.4 * gaze.0).clamp(-1., 1.), gaze.1) - self.gaze) * ease(dt, 0.055);
        self.lift = if tracking {
            self.air + 4.5 * smooth(9., 15., self.turn_speed.abs())
        } else {
            0.
        };
    }

    pub fn spin_turn(&mut self, progress: f32, dt: f32, params: &PhysicsParams) {
        if (0.05..0.4).contains(&progress) {
            let time_left = (0.4 - progress) * CatAction::SpinFall.duration();
            let mut turn = wrap(3. * FRAC_PI_4 - self.yaw) * (dt / time_left).min(1.);
            if let Some(rate) = self.turn_limit(params) {
                let step = rate * dt;
                turn = turn.clamp(-step, step);
            }
            self.yaw = wrap(self.yaw + turn);
            self.desired_yaw = self.yaw;
        }
    }

    fn follow(
        &mut self,
        dt: f32,
        params: &PhysicsParams,
        target: Point,
        velocity: Point,
        turn_limit: Option<f32>,
        back_off: bool,
    ) {
        let scale = params.scale();
        let error = (target - self.pos).floor(scale);
        let distance = error.len();
        let pace = velocity.0.hypot(velocity.1 * 0.544);
        let anticipation = smooth(150., 420., pace);
        let lead = (velocity * ((0.045 + 0.07 * anticipation) * (1. - self.hold)))
            .limited(1.6 * PAW_REACH);
        let predicted = error + lead;
        // Hysteresis prevents flipping back and forth when the cursor goes
        // through the cat on a reversal.
        if self.backing > 7. && pace > 110. && self.turn.is_none() {
            self.reversing = true;
        }
        if pace < 70. || self.hold > 0. || velocity.dot(error) > 0.3 * PAW_REACH * velocity.len() {
            self.reversing = false;
        }
        if let Some((face, rate)) = self.turn {
            self.desired_yaw =
                wrap(self.desired_yaw + wrap(face - self.desired_yaw).clamp(-rate * dt, rate * dt));
            if wrap(face - self.yaw).abs() < 0.03 {
                self.turn = None;
            }
        } else if self.reversing {
            self.desired_yaw = velocity.angle();
        } else if back_off {
            // The target is behind the facing direction only because the
            // spacing needs to grow. Hold the heading and back away instead
            // of turning around toward the target.
            self.desired_yaw = self.yaw;
        } else if self.hold < 0.3 && predicted.len() > (0.45 - 0.25 * anticipation) * PAW_REACH {
            self.desired_yaw = predicted.angle();
        }

        if self.turn.is_none() && !back_off {
            self.desired_yaw = self.edge_heading(target, scale, self.desired_yaw);
        }
        let mut delta = wrap(self.desired_yaw - self.yaw);
        if turn_limit.is_none()
            && delta.abs() > 2.4
            && self.turn_speed.abs() > 2.
            && delta * self.turn_speed < 0.
        {
            delta += self.turn_speed.signum() * TAU;
        }
        // Retain the user's spring controls as multipliers of the turn spring.
        let frequency = 21. * (params.spring_stiffness / 170.).sqrt();
        let damping = (params.spring_damping / 20.5).min(0.75 / (frequency * dt));
        let accel = frequency * (frequency * delta - 2. * damping * self.turn_speed);
        let rate = turn_limit.unwrap_or(17.);
        self.turn_speed = (self.turn_speed + accel * dt).clamp(-rate, rate);
        self.yaw = wrap(self.yaw + self.turn_speed * dt);
        let dir = Point::heading(self.yaw);
        if let Some(speed) = &mut self.dash_speed {
            // Dash distance and available travel are both measured on screen.
            // The paw starts its wind-up only when the remaining gap is small.
            let delta = target - (dir * PAW_REACH).screen(scale) - self.pos;
            let limit = self.movement.run.min(params.max_speed);
            *speed = (*speed + limit * dt / 0.07)
                .min(limit)
                .min(delta.len() / 0.055 + 40.);
            let travel = *speed * dt;
            self.pos = self.pos + delta.limited(travel);
            if delta.len() <= travel {
                self.dash_speed = None;
            }
            return;
        }
        let mut step = Point::default();
        if self.turn.is_some() {
            step = (error - dir * PAW_REACH).limited(700. * dt);
        } else if back_off {
            // Move the feet backwards while the facing stays on the pointer.
            let miss = error - dir * PAW_REACH;
            step = miss * ease(dt, 0.08);
        } else {
            // Tow from outside paw reach, back-step inside it. Teleports
            // accelerate into a short dash instead of snapping across a screen.
            let excess = (distance - PAW_REACH).max(0.);
            if excess > 0. {
                let pull = (excess * ease(dt, 0.026)).max(excess - 34.);
                step = error * (pull / distance);
            }
            let remaining = error - step;
            let range = remaining.len();
            let miss = remaining - dir * PAW_REACH;
            let align = if range < 0.45 * PAW_REACH {
                1.
            } else {
                smooth(-0.1, 0.7, remaining.dot(dir) / range)
            };
            let depth = miss.0.hypot(miss.1 * 0.544).max(1e-5);
            let limit = 200. * miss.len() / depth
                * align
                * (1. - 0.92 * smooth(260., 700., pace))
                * if self.reversing { 0.15 } else { 1. }
                * if range < PAW_REACH + 0.5 { 1. } else { 0.4 };
            let reverse = -velocity.dot(dir);
            let sidestep = smooth(4., 13., self.backing) * (1. - smooth(95., 125., pace));
            step = step
                + (miss * ease(dt, 0.06)).limited(limit * dt)
                    * (1. - 0.85 * sidestep * smooth(4., 25., reverse));
            if reverse > 4. {
                let lateral = velocity.dot(dir.left());
                if lateral.abs() > 0.3 * pace && self.backing < 10. {
                    self.sidestep = -lateral.signum();
                } else if self.sidestep == 0. {
                    self.sidestep = dir.0.signum();
                }
                self.backing = (self.backing + reverse * dt * dir.0.hypot(dir.1 * 0.544)).min(60.);
                step =
                    step + dir.left() * (self.sidestep * dt * (5.5 * sidestep * reverse).min(430.));
            } else {
                self.backing = (self.backing - dt * (40. + (-reverse).max(0.))).max(0.);
                if self.backing == 0. {
                    self.sidestep = 0.;
                }
            }
        }
        self.pos = self.pos
            + step
                .screen(scale)
                .limited(params.max_speed.min(self.movement.run) * dt);
    }

    fn step_gait(&mut self, dt: f32, params: &PhysicsParams, forward: f32, action: CatAction) {
        let dir = Point::heading(self.yaw);
        // Gait selection follows the speed on screen. Projection and scale
        // affect how far the feet reach, never the skin's speed thresholds.
        let speed = self.velocity.len();
        let base = MovementProfile::default();
        let walk_factor = (self.movement.slow / base.slow).min(1.);
        let run_at = self.movement.brisk * (params.run_speed_on / base.brisk);
        self.slow_time = if speed < params.walk_speed_off * walk_factor {
            self.slow_time + dt
        } else {
            0.
        };
        self.run_time = if speed > run_at {
            self.run_time + dt
        } else {
            0.
        };
        let running = if self.gait == CatAction::Run {
            speed >= run_at * (130. / 185.)
        } else {
            self.run_time > 0.07 * (1. - smooth(1.03 * run_at, 1.57 * run_at, speed))
        };
        // A close strike may walk back to the pointer using step_back's
        // return path. Only the outward leg follows the retreat's phase.
        let retreat = self.retreat.as_ref().filter(|_| !action.is_striking());
        self.gait = if let Some(rest) = retreat {
            if rest.progress < 1. {
                CatAction::Walk
            } else {
                CatAction::Idle
            }
        } else if self.frozen {
            CatAction::Idle
        } else if self.turn.is_some() {
            CatAction::Walk
        } else if self.slow_time > 0.05 {
            CatAction::Idle
        } else if running && action != CatAction::Stretch {
            CatAction::Run
        } else if speed > params.walk_speed_on * walk_factor || self.gait == CatAction::Walk {
            CatAction::Walk
        } else {
            CatAction::Idle
        };

        let mut air = 0.;
        self.stride = 1.;
        if let Some(rest) = retreat {
            self.stride = rest.stride_scale;
            self.phase = -TAU * rest.strides * rest.progress;
        } else if self.gait != CatAction::Idle {
            let run = self.gait == CatAction::Run;
            let (stride, baseline, max_rate, ceiling): (f32, f32, f32, f32) = if run {
                (100., 2.9, 4.6, self.movement.run)
            } else {
                (40., 2.4, 3.5, self.movement.brisk)
            };
            // Use the measured speed, but don't turn a slow gait into a
            // scramble when the user shrinks the artwork. Lengthen each
            // stride before capping cadence at the skin's nominal rate.
            let cadence = max_rate.min(ceiling / stride);
            self.stride = (self.speed / (stride * baseline.min(cadence)))
                .clamp(1., 1.32 + 0.48 * dir.1.powi(4));
            let rate = forward / (stride * self.stride);
            let mut hz = rate.clamp(-cadence, cadence);
            if run {
                let minimum = (1.6 * (self.movement.run / base.run).min(1.).sqrt()).min(cadence);
                if (-0.3..minimum).contains(&hz) {
                    hz = minimum;
                }
                // The gallop has two all-feet-off-ground intervals. Extend
                // those instead of cycling the legs faster during a sprint.
                let phase = self.phase / TAU;
                let airborne = if (0.34..0.43).contains(&phase) {
                    (phase - 0.34) / 0.09
                } else if phase > 0.78 {
                    (phase - 0.78) / 0.22
                } else {
                    0.
                };
                air = 9. * (PI * airborne).sin() * smooth(1., 2.4, rate.abs() / max_rate);
                if airborne > 0. {
                    hz *= 1. - 0.4 * smooth(1., 2., rate.abs() / max_rate);
                }
            }
            self.phase = (self.phase + hz * dt * TAU).rem_euclid(TAU);
        }
        self.air += (air - self.air) * ease(dt, 0.03);
    }
}
