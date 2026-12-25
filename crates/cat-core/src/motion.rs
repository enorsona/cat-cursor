//! Follow the pointer on the projected floor. Yaw is measured clockwise from
//! screen right. The origin is between the feet, not at the sprite centre.
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::ops::{Add, Mul, Sub};

use crate::{CatAction, ELEV_SIN, MODEL_SCALE, PAW_REACH, PhysicsParams};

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

#[derive(Clone, Debug)]
struct Dash {
    speed: f32,
    limit: f32,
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
    dash: Option<Dash>,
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
            self.pos = self.pos + self.reach(self.scale - scale);
            self.scale = scale;
        }
    }

    fn reach(&self, scale: f32) -> Point {
        (Point::heading(self.yaw) * PAW_REACH).screen(scale)
    }

    pub fn miss(&self, target: Point, scale: f32) -> f32 {
        (target - self.pos - self.reach(scale)).len()
    }

    pub fn correction(&self, target: Point, scale: f32, side: f32) -> Point {
        let dir = Point::heading(self.yaw);
        let to = (target - self.pos).floor(scale);
        Point(to.dot(dir.left()) - side, to.dot(dir) - PAW_REACH).limited(26.0)
    }

    pub fn dash_to(&mut self, target: Point, scale: f32) {
        let remaining = (target - self.pos).floor(scale).len() - PAW_REACH;
        self.dash = Some(Dash {
            limit: (remaining / 0.30).clamp(500., 9000.),
            speed: 0.,
        });
    }

    pub fn delay_strike(&self, target: Point, scale: f32) -> bool {
        self.dash.as_ref().is_some_and(|dash| {
            (target - self.pos).floor(scale).len() - PAW_REACH > 0.07 * dash.speed
        })
    }

    pub fn cancel_turn(&mut self) {
        self.turn = None;
    }

    pub fn roll_turn(&mut self) {
        if self.speed < 20. && self.dash.is_none() {
            self.turn = Some((
                FRAC_PI_2 - 65f32.to_radians() * self.yaw.cos().signum(),
                260. / PAW_REACH,
            ));
        }
    }

    pub fn settled(&self) -> bool {
        self.turn.is_none() && self.dash.is_none() && self.gait == CatAction::Idle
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

    /// Circle the hotspot towards a readable front three-quarter view.
    pub fn face_viewer(&mut self, target: Point, scale: f32) {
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

    pub fn update(
        &mut self,
        dt: f32,
        params: &PhysicsParams,
        target: Point,
        velocity: Point,
        action: CatAction,
    ) {
        let scale = params.scale();
        // Config reload may replace params directly rather than calling set_scale.
        self.rescale(scale);
        let previous = self.pos;
        let previous_vel = self.velocity.floor(scale);
        let input_vel = velocity.floor(scale);
        if self.frozen {
            self.turn_speed *= (-dt / 0.05).exp();
            self.dash = None;
            self.turn = None;
        } else {
            // Small integration steps keep the damped turn stable even at 20 fps.
            let steps = (dt / 0.006).ceil().max(1.) as u32;
            for i in 1..=steps {
                let goal = self.aim + (target - self.aim) * (i as f32 / steps as f32);
                self.follow(dt / steps as f32, params, goal, input_vel);
            }
        }
        self.aim = target;
        self.velocity = (self.pos - previous) * (1. / dt);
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
        let look = (target - self.pos).floor(scale) + input_vel * 0.12;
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
        self.head_yaw += (head - self.head_yaw) * ease(dt, 0.055);
        self.gaze = self.gaze
            + (Point((1.4 * gaze.0).clamp(-1., 1.), gaze.1) - self.gaze) * ease(dt, 0.055);
        self.lift = if tracking {
            self.air + 4.5 * smooth(9., 15., self.turn_speed.abs())
        } else {
            0.
        };
    }

    pub fn spin_turn(&mut self, progress: f32, dt: f32) {
        if (0.05..0.4).contains(&progress) {
            let time_left = (0.4 - progress) * CatAction::SpinFall.duration();
            self.yaw = wrap(self.yaw + wrap(3. * FRAC_PI_4 - self.yaw) * (dt / time_left).min(1.));
            self.desired_yaw = self.yaw;
        }
    }

    fn follow(&mut self, dt: f32, params: &PhysicsParams, target: Point, velocity: Point) {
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
        } else if self.hold < 0.3 && predicted.len() > (0.45 - 0.25 * anticipation) * PAW_REACH {
            self.desired_yaw = predicted.angle();
        }

        if self.turn.is_none() {
            self.desired_yaw = self.edge_heading(target, scale, self.desired_yaw);
        }
        let mut delta = wrap(self.desired_yaw - self.yaw);
        if delta.abs() > 2.4 && self.turn_speed.abs() > 2. && delta * self.turn_speed < 0. {
            delta += self.turn_speed.signum() * TAU;
        }
        // Retain the user's spring controls as multipliers of the turn spring.
        let frequency = 21. * (params.spring_stiffness / 170.).sqrt();
        let damping = (params.spring_damping / 20.5).min(0.75 / (frequency * dt));
        let accel = frequency * (frequency * delta - 2. * damping * self.turn_speed);
        self.turn_speed = (self.turn_speed + accel * dt).clamp(-17., 17.);
        self.yaw = wrap(self.yaw + self.turn_speed * dt);
        let dir = Point::heading(self.yaw);
        let mut step = Point::default();
        if self.turn.is_some() {
            step = (error - dir * PAW_REACH).limited(700. * dt);
        } else {
            // Tow from outside paw reach, back-step inside it. Teleports
            // accelerate into a short dash instead of snapping across a screen.
            let excess = (distance - PAW_REACH).max(0.);
            if excess > 0. {
                let pull = if let Some(dash) = &mut self.dash {
                    dash.limit = dash.limit.max(excess / 0.35);
                    dash.speed = (dash.speed + dash.limit * dt / 0.07)
                        .min(dash.limit)
                        .min(excess / 0.055 + 40.);
                    (dash.speed * dt).min(excess)
                } else {
                    (excess * ease(dt, 0.026)).max(excess - 34.)
                };
                step = error * (pull / distance);
            }
            let remaining = error - step;
            let range = remaining.len();
            if range < PAW_REACH + 5. {
                self.dash = None;
            }
            if self.dash.is_none() {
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
                    self.backing =
                        (self.backing + reverse * dt * dir.0.hypot(dir.1 * 0.544)).min(60.);
                    step = step
                        + dir.left() * (self.sidestep * dt * (5.5 * sidestep * reverse).min(430.));
                } else {
                    self.backing = (self.backing - dt * (40. + (-reverse).max(0.))).max(0.);
                    if self.backing == 0. {
                        self.sidestep = 0.;
                    }
                }
            }
        }
        self.pos = self.pos + step.screen(scale).limited(params.max_speed * dt);
    }

    fn step_gait(&mut self, dt: f32, params: &PhysicsParams, forward: f32, action: CatAction) {
        let dir = Point::heading(self.yaw);
        let speed = self.speed * dir.0.hypot(0.72 * dir.1);
        self.slow_time = if speed < params.walk_speed_off {
            self.slow_time + dt
        } else {
            0.
        };
        self.run_time = if speed > params.run_speed_on {
            self.run_time + dt
        } else {
            0.
        };
        let running = if self.gait == CatAction::Run {
            speed >= params.run_speed_on * (130. / 185.)
        } else {
            self.run_time > 0.07 * (1. - smooth(190., 290., speed))
        };
        self.gait = if self.frozen {
            CatAction::Idle
        } else if self.turn.is_some() {
            CatAction::Walk
        } else if self.slow_time > 0.05 {
            CatAction::Idle
        } else if running && action != CatAction::Stretch {
            CatAction::Run
        } else if speed > params.walk_speed_on || self.gait == CatAction::Walk {
            CatAction::Walk
        } else {
            CatAction::Idle
        };

        let mut air = 0.;
        self.stride = 1.;
        if self.gait != CatAction::Idle {
            let run = self.gait == CatAction::Run;
            let (stride, baseline, max_rate) = if run {
                (100., 2.9, 4.6)
            } else {
                (40., 2.4, 3.5)
            };
            self.stride = (self.speed / (stride * baseline)).clamp(1., 1.32 + 0.48 * dir.1.powi(4));
            let rate = forward / (stride * self.stride);
            let mut hz = rate.clamp(-max_rate, max_rate);
            if run {
                if (-0.3..1.6).contains(&hz) {
                    hz = 1.6;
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
