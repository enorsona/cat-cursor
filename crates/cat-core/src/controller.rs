use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use crate::motion::{Motion, Point, ease, smooth};
use crate::shake::Shake;
use crate::{
    CatAction, CatCoat, Direction8, DotMode, GlobalInput, MouseButton, PhysicsParams, RenderState,
};

const HIT: f32 = 0.4;
const SEATED: f32 = 0.2775;
const RISEN: f32 = 0.36;

#[derive(Debug, Clone, Default)]
struct Wheel {
    input: f32,
    direction: f32,
    quiet: f32,
    rate: f32,
    speed: f32,
    turns: f32,
    travelled: f32,
}

impl Wheel {
    fn input(&mut self, pixels: f32) {
        self.input += pixels.clamp(-600., 600.);
        self.direction = pixels.signum();
        self.quiet = 0.16;
    }

    fn step(&mut self, dt: f32) -> bool {
        self.rate += (self.input.abs() / dt - self.rate) * ease(dt, 0.14);
        self.input = 0.;
        self.quiet = (self.quiet - dt).max(0.);
        let target = if self.quiet > 0. {
            self.direction * (1.15 + 1.85 * smooth(250., 4500., self.rate))
        } else {
            self.speed.signum() * 3.3
        };
        self.speed += (target - self.speed) * ease(dt, 0.07);
        // Finish passing the upright pose in the current direction, even
        // after a single wheel notch. Don't restart the clip on every event.
        let before = (self.turns - 0.9).floor();
        self.turns += self.speed * dt;
        self.travelled += self.speed.abs() * dt;
        self.quiet == 0. && self.travelled > 0.6 && before != (self.turns - 0.9).floor()
    }
}

#[derive(Debug, Clone, Default)]
struct Pointer {
    pos: Point,
    resting_at: Point,
    last_move: Option<f64>,
    moved: bool,
    samples: VecDeque<(f64, Point)>,
}

impl Pointer {
    /// A 50 ms velocity window prevents one noisy mouse sample from
    /// reversing the cat. Interpolate the sample at the start of the window.
    fn velocity(&mut self, time: f64) -> Point {
        self.samples.push_back((time, self.pos));
        let start = time - 0.05;
        while self.samples.len() > 1 && self.samples[1].0 <= start {
            self.samples.pop_front();
        }
        let (t, mut origin) = self.samples[0];
        if t < start
            && let Some(&(next, p)) = self.samples.get(1)
        {
            origin = origin + (p - origin) * ((start - t) / (next - t)) as f32;
        }
        (self.pos - origin) * 20.
    }
}

#[derive(Debug, Clone, Default)]
struct Paws {
    queue: VecDeque<CatAction>,
    hit_at: Option<Point>,
    right_at: Option<f64>,
    drag_origin: Option<Point>,
    ripples: [Option<crate::Ripple>; 4],
}

#[derive(Debug, Clone)]
pub struct CatWorld {
    pub params: PhysicsParams,
    pub show_cat: bool,
    pub dot_mode: DotMode,
    pub coat: CatCoat,
    pointer: Pointer,
    motion: Motion,
    wheel: Wheel,
    paws: Paws,
    shake: Shake,
    cooldown: f64,
    purr_origin: Point,
    purr_radius: f32,
    far_time: f32,
    fast_wake: bool,
    hop: f32,
    action: CatAction,
    anim_time: f32,
    progress: f32,
    idle: f64,
    clock: f64,
    dot_alpha: f32,
}

impl CatWorld {
    pub fn new(params: PhysicsParams) -> Self {
        Self {
            params,
            show_cat: true,
            dot_mode: DotMode::Off,
            coat: CatCoat::Black,
            pointer: Pointer::default(),
            motion: Motion::default(),
            wheel: Wheel::default(),
            paws: Paws::default(),
            shake: Shake::default(),
            cooldown: 0.,
            purr_origin: Point::default(),
            purr_radius: 0.,
            far_time: 0.,
            fast_wake: false,
            hop: 0.,
            action: CatAction::Idle,
            anim_time: 0.,
            progress: 0.,
            idle: 0.,
            clock: 0.,
            dot_alpha: 0.,
        }
    }

    /// 逻辑屏幕尺寸，用于停下后选择能看到猫脸的朝向。
    pub fn set_bounds(&mut self, width: f32, height: f32) {
        self.motion.bounds = (width > 0. && height > 0.).then_some(Point(width, height));
    }

    /// 新屏幕的坐标没有与上一帧相连的运动轨迹。仅延续仍然按住的拖动。
    pub fn switch_screen(&mut self, width: f32, height: f32, x: f32, y: f32) {
        if ![width, height, x, y].iter().all(|value| value.is_finite())
            || width <= 0.
            || height <= 0.
        {
            return;
        }
        let mut next = Self {
            clock: self.clock,
            coat: self.coat,
            show_cat: self.show_cat,
            dot_mode: self.dot_mode,
            ..Self::new(self.params.clone())
        };
        next.set_bounds(width, height);
        let local = Point(x, y);
        next.move_pointer(local);
        if self.paws.drag_origin.is_some() {
            next.paws.drag_origin = Some(local);
            if self.action == CatAction::Stretch {
                next.action = self.action;
                next.anim_time = self.anim_time;
                next.progress = self.progress;
            }
        }
        *self = next;
    }

    /// 以落爪点为中心缩放，坐下或睡眠时也能立即对齐。
    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0. {
            self.params.cat_scale = scale.clamp(0.35, 3.);
            self.motion.rescale(self.params.scale());
        }
    }

    fn target(&self) -> Point {
        let (x, y) = self.params.anchor_offset;
        self.pointer.pos + Point(x, y)
    }

    fn start(&mut self, action: CatAction) {
        if matches!(self.action, CatAction::Purr360 | CatAction::SpinFall) {
            self.cooldown = self.clock + 1.2;
            self.shake.reset(self.pointer.pos, self.clock);
        }
        self.action = action;
        self.anim_time = 0.;
        self.progress = if action == CatAction::LieDown {
            SEATED
        } else {
            0.
        };
        self.paws.hit_at = None;
    }

    fn reset_idle(&mut self) {
        self.idle = 0.;
        self.pointer.resting_at = self.pointer.pos;
    }

    pub fn push_input(&mut self, input: GlobalInput) {
        use CatAction::*;
        match input {
            GlobalInput::PointerMove { x, y } if x.is_finite() && y.is_finite() => {
                self.move_pointer(Point(x, y))
            }
            GlobalInput::MouseUp(MouseButton::Left) => {
                self.paws.drag_origin = None;
                if self.action == Stretch {
                    self.reset_idle();
                    self.start(self.motion.gait);
                }
            }
            _ if self.action == SpinFall => {}
            GlobalInput::MouseDown(button) if self.action != Stretch => self.press(button),
            GlobalInput::Scroll { delta_x, delta_y } if self.action != Stretch => {
                let amount = if delta_y.abs() >= delta_x.abs() {
                    -delta_y
                } else {
                    delta_x
                };
                if amount.is_finite() && amount.abs() > 0.01 {
                    self.reset_idle();
                    self.wheel.input(amount);
                    if !self.action.is_striking()
                        && self.paws.queue.is_empty()
                        && self.action != Roll
                    {
                        self.start_roll();
                    }
                }
            }
            GlobalInput::Loading(false) if self.action == Loading => {
                self.reset_idle();
                self.start(Sit);
            }
            GlobalInput::Meow | GlobalInput::Loading(true) => {
                self.reset_idle();
                self.paws.queue.clear();
                self.paws.drag_origin = None;
                self.wheel = Wheel::default();
                self.start(if input == GlobalInput::Meow {
                    Meow
                } else {
                    Loading
                });
            }
            _ => {}
        }
    }

    fn move_pointer(&mut self, pos: Point) {
        use CatAction::*;
        let previous = self.pointer.pos;
        self.pointer.pos = pos;
        let Some(last) = self.pointer.last_move else {
            self.pointer.last_move = Some(self.clock);
            self.pointer.samples.push_back((self.clock, pos));
            self.motion.start(self.target(), self.params.scale());
            self.shake.reset(pos, self.clock);
            self.reset_idle();
            return;
        };
        if pos == previous {
            return;
        }
        self.pointer.last_move = Some(self.clock);
        if self.action == SpinFall {
            return;
        }
        let drift = (pos - self.pointer.resting_at).len();
        let jump =
            (pos - previous).len() > 150. && (self.clock - last > 0.07 || !self.pointer.moved);
        self.pointer.moved = true;
        if jump {
            self.motion.dash_to(self.target(), self.params.scale());
            self.pointer.samples.clear();
            self.shake.reset(pos, self.clock);
        } else if self.clock - last > 0.6 {
            self.shake.reset(previous, self.clock);
        }
        let threshold = match self.action {
            Sleep | LieDown => 5.,
            Sit => 3.5,
            _ => 2.5,
        };
        if drift > threshold {
            self.motion.cancel_turn();
            match self.action {
                Loading | Sit => self.start(Idle),
                LieDown if self.progress < SEATED + 0.12 => self.start(Idle),
                Sleep | LieDown => {
                    self.fast_wake = drift > 26.;
                    self.hop = if self.fast_wake { 0.3 } else { 0. };
                    self.start(WakeUp);
                }
                WakeUp if !self.fast_wake && drift > 26. => self.fast_wake = true,
                _ => {}
            }
            if self.action != WakeUp {
                self.reset_idle();
            }
        }
        if self
            .paws
            .drag_origin
            .is_some_and(|start| (pos - start).len() > 10.)
            && self.action != Stretch
        {
            self.paws.queue.clear();
            self.wheel = Wheel::default();
            self.start(Stretch);
        }
        if self.action == Stretch || self.clock < self.cooldown {
            return;
        }
        if let Some(action) = self.shake.push(pos, self.clock) {
            if self.action == Purr360 && action == Purr360 {
                return;
            }
            self.purr_origin = self.motion.steady_target(pos);
            self.purr_radius = (1.2 * self.shake.amplitude).max(80. * self.params.scale());
            self.far_time = 0.;
            self.paws.queue.clear();
            self.paws.drag_origin = None;
            self.wheel = Wheel::default();
            self.start(action);
        }
    }

    fn press(&mut self, button: MouseButton) {
        use CatAction::*;
        let strike = match button {
            MouseButton::Left => {
                self.paws.drag_origin = Some(self.pointer.pos);
                PawLeft
            }
            MouseButton::Right => {
                if self.paws.right_at.is_some_and(|t| self.clock - t < 0.06) {
                    return;
                }
                self.paws.right_at = Some(self.clock);
                PawRight
            }
            MouseButton::Middle => PawBoth,
        };
        self.reset_idle();
        self.motion.cancel_turn();
        if self.action == Roll {
            self.wheel = Wheel::default();
        }
        if self.action.is_striking() || self.motion.delay_strike(self.target(), self.params.scale())
        {
            if self.paws.queue.len() == 3 {
                self.paws.queue.pop_back();
            }
            self.paws.queue.push_back(strike);
            if !self.action.is_striking() {
                self.start(self.motion.gait);
            }
        } else {
            self.start(strike);
        }
    }

    fn strike(&mut self, dt: f32) {
        let queued = !self.paws.queue.is_empty();
        let speed = if queued { 1.7 } else { 1. } * if self.progress < HIT { 1. } else { 1.25 };
        self.progress += dt * speed / self.action.duration();
        if self.progress >= HIT && self.paws.hit_at.is_none() {
            // Capture the target at contact. The paw stays planted while the
            // cursor moves on, and the ripple starts on that same frame.
            self.paws.hit_at = Some(self.target());
            self.paws.ripples.rotate_right(1);
            let scale = if self.action == CatAction::PawBoth {
                1.4
            } else {
                1.
            };
            self.paws.ripples[0] = Some((self.pointer.pos.tuple(), 0., scale));
        } else if queued && self.progress > HIT + 0.08 {
            let next = self.paws.queue.pop_front().unwrap();
            self.start(next);
            self.progress = 0.10;
        } else if self.progress >= 1. {
            self.reset_idle();
            if self.wheel.quiet > 0. {
                self.start_roll();
            } else {
                self.start(self.motion.gait);
            }
        }
    }

    fn paw_offset(&self) -> Point {
        use CatAction::*;
        let side = match self.action {
            PawLeft => 5.,
            PawRight => -5.,
            PawBoth | Stretch => 0.,
            _ => return Point::default(),
        };
        let target = self.paws.hit_at.unwrap_or_else(|| self.target());
        let weight = if self.action == Stretch {
            1.
        } else {
            smooth(0.12, HIT, self.progress) * (1. - smooth(0.56, 0.86, self.progress))
        };
        self.motion.correction(target, self.params.scale(), side) * weight
    }

    fn start_roll(&mut self) {
        self.wheel.turns = 0.;
        self.wheel.travelled = 0.;
        self.wheel.speed = 0.;
        self.motion.roll_turn();
        self.start(CatAction::Roll);
    }

    fn advance_action(&mut self, dt: f32, speed: f32) {
        use CatAction::*;
        self.anim_time += dt;
        if self.action.is_striking() {
            self.strike(dt);
            return;
        }
        self.progress += dt / self.action.duration();
        match self.action {
            Idle | Walk | Run => {
                self.progress = self.progress.fract();
                if self.paws.queue.is_empty()
                    && self.motion.settled()
                    && self.shake.center.is_none()
                {
                    if self.idle > 0.5 {
                        self.motion.face_viewer(self.target(), self.params.scale());
                    }
                    if self.motion.settled() && self.idle >= f64::from(self.params.sit_after_secs) {
                        self.start(Sit);
                    }
                }
            }
            Sit if self.idle >= f64::from(self.params.idle_sleep_secs) => self.start(LieDown),
            LieDown if self.progress >= 1. => self.start(Sleep),
            WakeUp => {
                let drift = (self.pointer.pos - self.pointer.resting_at).len();
                if speed > 260. && drift > 8. {
                    self.fast_wake = true;
                }
                if self.fast_wake {
                    self.progress += dt * (RISEN / 0.26 - 1. / WakeUp.duration());
                }
                if self.progress >= if self.fast_wake { RISEN } else { 1. } {
                    self.reset_idle();
                    self.start(Idle);
                }
            }
            SpinFall | Purr360 => {
                self.reset_idle();
                if self.action == SpinFall {
                    self.motion.spin_turn(self.progress, dt);
                } else if (self.pointer.pos - self.purr_origin)
                    .floor(self.params.scale())
                    .len()
                    * self.params.scale()
                    > self.purr_radius
                {
                    self.far_time += dt;
                } else {
                    self.far_time = 0.;
                }
                if self.progress >= 1. || self.far_time > 0.14 {
                    if self.action == SpinFall
                        && (self.target() - self.motion.pos)
                            .floor(self.params.scale())
                            .len()
                            > crate::PAW_REACH + 30.
                    {
                        self.motion.dash_to(self.target(), self.params.scale());
                    }
                    self.start(Idle);
                }
            }
            Roll => {
                self.reset_idle();
                if self.wheel.step(dt) {
                    self.start(Idle);
                } else {
                    self.progress = self.wheel.turns.rem_euclid(1.);
                }
            }
            Loading | Meow if self.progress >= 1. => {
                self.reset_idle();
                self.start(if self.action == Loading {
                    Sit
                } else {
                    self.motion.gait
                });
            }
            Stretch | Sit | Sleep => self.progress = self.progress.fract(),
            _ => {}
        }
    }

    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0. || self.pointer.last_move.is_none() {
            return;
        }
        // A 15 Hz display still advances 1/15 s per frame. Limit catch-up
        // after suspension, without slowing clips at supported frame rates.
        let dt = dt.min(0.1);
        let steps = (dt * 60.).round().max(1.) as u32;
        for _ in 0..steps {
            self.tick(dt / steps as f32);
        }
    }

    fn tick(&mut self, dt: f32) {
        use CatAction::*;
        self.clock += f64::from(dt);
        self.idle += f64::from(dt);
        self.hop = (self.hop - dt).max(0.);
        for ripple in &mut self.paws.ripples {
            *ripple = ripple.and_then(|(pos, age, scale)| {
                let next = age + dt / 0.5;
                (next < 1.).then_some((pos, next, scale))
            });
        }
        if self.action != Roll {
            self.wheel.quiet = (self.wheel.quiet - dt).max(0.);
            if self.wheel.quiet == 0. {
                self.wheel.input = 0.;
            }
        }
        if self.clock - self.shake.last_turn > 0.35 {
            self.shake.center = None;
        }
        let velocity = self.pointer.velocity(self.clock);
        let scale = self.params.scale();
        self.motion.frozen = matches!(self.action, Sit | LieDown | Sleep | SpinFall)
            || (self.action == WakeUp && !self.fast_wake);
        let center = self.shake.center.filter(|center| {
            !matches!(self.action, Stretch | SpinFall | Purr360)
                && !self.action.is_striking()
                && (*center - self.pointer.pos).floor(scale).len()
                    <= 1.25 * self.shake.amplitude / scale + 40.
        });
        let hold = self.motion.steady(center, dt);
        let (target, speed) = if self.action == Purr360 {
            (
                self.target() + (self.purr_origin - self.pointer.pos),
                Point::default(),
            )
        } else {
            (
                self.target() + (self.motion.steady_target(self.pointer.pos) - self.pointer.pos),
                velocity * (1. - hold),
            )
        };
        self.motion
            .update(dt, &self.params, target, speed, self.action);
        if !self.action.is_striking()
            && !self.motion.delay_strike(self.target(), scale)
            && let Some(strike) = self.paws.queue.pop_front()
        {
            self.start(strike);
        }
        self.advance_action(dt, velocity.len());
        if matches!(self.action, Idle | Walk | Run) && self.motion.gait != self.action {
            self.start(self.motion.gait);
        }
        let threshold = if matches!(self.action, SpinFall | Purr360) {
            16.
        } else {
            70.
        };
        let visible = match self.dot_mode {
            DotMode::Off => false,
            DotMode::Always => true,
            DotMode::Smart => self.motion.miss(self.target(), scale) > threshold,
        };
        self.dot_alpha += (u8::from(visible) as f32 - self.dot_alpha)
            * ease(dt, if visible { 0.10 } else { 0.06 });
        if !visible && self.dot_alpha < 0.02 {
            self.dot_alpha = 0.;
        }
    }

    pub fn snapshot(&self) -> RenderState {
        let m = &self.motion;
        RenderState {
            cursor_pos: self.pointer.pos.tuple(),
            has_cursor: self.pointer.last_move.is_some(),
            cat_pos: m.pos.tuple(),
            cat_vel: m.velocity.tuple(),
            yaw: m.yaw,
            direction: Direction8::from_yaw(m.yaw),
            bank_roll: m.bank,
            body_pitch: m.pitch,
            tail_sway: m.tail,
            eye_look: m.gaze.tuple(),
            head_yaw: m.head_yaw,
            eye_open: 1.,
            gait_phase: m.phase,
            gait: m.gait,
            stride_scale: m.stride.max(1.),
            lift: m.lift + 11. * (self.hop / 0.3 * PI).sin(),
            paw_offset: self.paw_offset().tuple(),
            roll_angle: self.wheel.turns * TAU,
            roll_direction: self.wheel.direction,
            action: self.action,
            anim_time: self.anim_time,
            action_progress: self.progress,
            total_time: self.clock as f32,
            dot_alpha: self.dot_alpha,
            dot_mode: self.dot_mode,
            click_ripple: self.paws.ripples[0].map(|(pos, age, _)| (pos, age)),
            ripples: self.paws.ripples,
            show_cat: self.show_cat,
            show_dot: self.dot_mode != DotMode::Off && self.dot_alpha > 0.01,
            coat: self.coat,
        }
    }
}
