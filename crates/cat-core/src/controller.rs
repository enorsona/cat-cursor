use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use crate::behavior::{Behavior, Event, Runtime, SleepTiming};
use crate::motion::{Motion, Point, ease, keep_offset, smooth};
use crate::pursuit::Pursuit;
use crate::shake::Shake;
use crate::{
    CatAction, CatCoat, Direction8, DotMode, FollowTuning, GlobalInput, MouseButton,
    MovementProfile, PhysicsParams, RenderState,
};

const HIT: f32 = 0.4;
const SEATED: f32 = 0.2775;
const RISEN: f32 = 0.36;

#[derive(Debug, Clone)]
enum AfterWake {
    Circle,
    Scroll(f32),
    Strike(CatAction, Option<crate::Reaction>),
}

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
    pursuit: Pursuit,
    follow: FollowTuning,
    follow_velocity: Point,
    follow_offset: Point,
    watch_until: Option<f64>,
    behavior: Option<Runtime>,
    preview: Option<crate::PreviewClip>,
    wheel: Wheel,
    paws: Paws,
    shake: Shake,
    cooldown: f64,
    purr_origin: Point,
    purr_radius: f32,
    far_time: f32,
    fast_wake: bool,
    after_wake: Option<AfterWake>,
    wake_from_lie_down: Option<f32>,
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
            coat: CatCoat::default(),
            pointer: Pointer::default(),
            motion: Motion::default(),
            pursuit: Pursuit::default(),
            follow: FollowTuning::default(),
            follow_velocity: Point::default(),
            follow_offset: Point::default(),
            watch_until: None,
            behavior: None,
            preview: None,
            wheel: Wheel::default(),
            paws: Paws::default(),
            shake: Shake::default(),
            cooldown: 0.,
            purr_origin: Point::default(),
            purr_radius: 0.,
            far_time: 0.,
            fast_wake: false,
            after_wake: None,
            wake_from_lie_down: None,
            hop: 0.,
            action: CatAction::Idle,
            anim_time: 0.,
            progress: 0.,
            idle: 0.,
            clock: 0.,
            dot_alpha: 0.,
        }
    }

    /// Switching skins also discards pending reactions and cooldowns.
    pub fn set_behavior(&mut self, behavior: Option<Behavior>) {
        self.preview = None;
        self.after_wake = None;
        self.watch_until = None;
        let replaced = self.behavior.as_ref().is_some_and(Runtime::replaces_scroll);
        self.motion.turn_radius = behavior.as_ref().and_then(|b| b.turn_radius);
        self.behavior = behavior.map(Runtime::new);
        if replaced || self.behavior.as_ref().is_some_and(Runtime::replaces_scroll) {
            self.wheel = Wheel::default();
            if self.action == CatAction::Roll {
                self.motion.cancel_turn();
                self.start(self.motion.gait);
            }
        }
        if self.pointer.last_move.is_some() {
            self.emit(Event::Spawn);
        }
    }

    /// Show a single clip while normal movement and input continue.
    pub fn preview_clip(&mut self, name: &str, seconds: f32) -> Result<(), String> {
        if name.trim().is_empty() || name.len() > 64 || !(0.01..=60.).contains(&seconds) {
            return Err("preview requires a 1..=64 byte name and seconds in 0.01..=60".into());
        }
        let mut bytes = [0; 64];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        self.preview = Some(crate::PreviewClip {
            name: bytes,
            len: name.len() as u8,
            seconds,
            elapsed: 0.,
        });
        Ok(())
    }

    pub fn set_movement(&mut self, movement: MovementProfile) {
        if movement.validate().is_ok() {
            self.motion.movement = movement;
        }
    }

    pub fn movement(&self) -> MovementProfile {
        self.motion.movement
    }

    /// Configure how closely and directly the cat follows the pointer.
    pub fn set_follow(&mut self, follow: FollowTuning) {
        if follow.fatigue.is_finite()
            && follow.keep_distance.is_finite()
            && follow.give_way_scale.is_finite()
        {
            self.follow = FollowTuning {
                track_path: follow.track_path,
                fatigue: follow.fatigue.clamp(0., 1.),
                keep_distance: follow.keep_distance.clamp(0., 400.),
                give_way_scale: follow.give_way_scale.clamp(0., 3.),
            };
        }
    }

    pub fn follow(&self) -> FollowTuning {
        self.follow
    }

    pub fn mood(&self) -> &str {
        self.behavior.as_ref().map_or("calm", |b| &b.mood)
    }

    fn emit(&mut self, event: Event) {
        if let Some(runtime) = &mut self.behavior {
            let distance = (self.pointer.pos - self.motion.pos).len();
            let energy = self.pursuit.energy(runtime.personality());
            runtime.fire(event, self.clock, self.pointer.pos, energy, distance);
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
            pursuit: std::mem::take(&mut self.pursuit),
            coat: self.coat,
            show_cat: self.show_cat,
            dot_mode: self.dot_mode,
            ..Self::new(self.params.clone())
        };
        next.motion.movement = self.motion.movement;
        next.motion.turn_radius = self.motion.turn_radius;
        next.follow = self.follow;
        next.set_bounds(width, height);
        let local = Point(x, y);
        next.move_pointer(local);
        next.behavior = self.behavior.take();
        if self.pointer.last_move.is_none() {
            next.emit(Event::Spawn);
        } else if let Some(runtime) = &mut next.behavior {
            runtime.reset_screen();
        }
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

    fn sleep_timing(&self) -> Option<SleepTiming> {
        self.behavior.as_ref().and_then(Runtime::sleep_timing)
    }

    fn start(&mut self, action: CatAction) {
        let changed = self.action != action;
        self.wake_from_lie_down = (self.action == CatAction::LieDown
            && action == CatAction::WakeUp)
            .then_some(self.anim_time);
        if self.action == CatAction::WakeUp {
            self.after_wake = None;
        }
        if matches!(self.action, CatAction::Purr360 | CatAction::SpinFall) {
            self.cooldown = self.clock + 1.2;
            self.shake.reset(self.pointer.pos, self.clock);
        }
        self.action = action;
        self.anim_time = 0.;
        self.progress = if action == CatAction::LieDown && self.sleep_timing().is_none() {
            SEATED
        } else {
            0.
        };
        self.paws.hit_at = None;
        if (changed || matches!(action, CatAction::Loading | CatAction::Meow))
            && !(action == CatAction::Walk && self.motion.resting())
            && let Some(event) = Event::for_action(action)
        {
            self.emit(event);
        }
    }

    fn reset_idle(&mut self) {
        if let Some(runtime) = &mut self.behavior {
            runtime.reset_hover();
        }
        self.idle = 0.;
        self.pointer.resting_at = self.pointer.pos;
    }

    pub fn push_input(&mut self, input: GlobalInput) {
        use CatAction::*;
        if !matches!(input, GlobalInput::PointerMove { .. }) {
            self.watch_until = None;
            if let Some(runtime) = &mut self.behavior {
                runtime.reset_circle();
            }
        }
        match input {
            GlobalInput::PointerMove { x, y } if x.is_finite() && y.is_finite() => {
                self.move_pointer(Point(x, y))
            }
            GlobalInput::MouseUp(MouseButton::Left) => {
                if self.paws.drag_origin.take().is_some() {
                    self.reset_idle();
                }
                if self.action == Stretch {
                    self.emit(Event::DragEnd);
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
                    self.scroll(amount);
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

    fn wake_for_input(&mut self) {
        if self.action.is_resting() {
            if let Some(runtime) = &mut self.behavior {
                runtime.resume_motion();
            }
            self.fast_wake = false;
            self.start(CatAction::WakeUp);
        }
    }

    fn scroll(&mut self, amount: f32) {
        use CatAction::*;
        self.reset_idle();
        let event = if amount < 0. {
            Event::ScrollUp
        } else {
            Event::ScrollDown
        };
        let new_gesture = self.wheel.quiet == 0.;
        self.wheel.quiet = 0.16;
        let replaces = self.behavior.as_ref().is_some_and(Runtime::replaces_scroll);
        if (replaces || self.sleep_timing().is_some())
            && matches!(self.action, LieDown | Sleep | WakeUp)
        {
            if new_gesture && matches!(self.after_wake, None | Some(AfterWake::Circle)) {
                self.wake_for_input();
                self.after_wake = Some(AfterWake::Scroll(amount));
            }
            return;
        }
        if replaces {
            // Momentum packets and reversals belong to the first gesture.
            if !new_gesture || self.behavior.as_ref().is_some_and(Runtime::playing_scroll) {
                return;
            }
            if self.action == Sit {
                self.start(Idle);
            }
            self.emit(event);
            return;
        }
        if new_gesture || self.wheel.direction != amount.signum() {
            self.emit(event);
        }
        self.wheel.input(amount);
        if !self.action.is_striking() && self.paws.queue.is_empty() && self.action != Roll {
            self.start_roll();
        }
    }

    fn move_pointer(&mut self, pos: Point) {
        use CatAction::*;
        let previous = self.pointer.pos;
        self.pointer.pos = pos;
        let Some(last) = self.pointer.last_move else {
            self.pointer.last_move = Some(self.clock);
            self.pointer.samples.push_back((self.clock, pos));
            self.pursuit.reset(pos);
            self.motion.start(self.target(), self.params.scale());
            self.shake.reset(pos, self.clock);
            self.reset_idle();
            self.emit(Event::Spawn);
            return;
        };
        if pos == previous {
            return;
        }
        self.pointer.last_move = Some(self.clock);
        if self.action == SpinFall {
            return;
        }
        if self.behavior.as_ref().is_some_and(Runtime::playing_circle) {
            // Keep only the latest destination. Neither the eyes nor the
            // route should replay all those turns after the reaction.
            self.pursuit.reset(self.pursuit.position());
            self.pursuit.record(pos);
            self.shake.reset(pos, self.clock);
            return;
        }
        let drift = (pos - self.pointer.resting_at).len();
        if let Some(paw) = self.motion.leave_rest(pos) {
            let (x, y) = self.params.anchor_offset;
            self.pursuit.reset(paw - Point(x, y));
        }
        self.pursuit.record(pos);
        // A watch belongs to one departure, not to each sample. Keep the
        // real trail and focus while the feet stay planted on the ground.
        if self.watch_until.is_none()
            && (matches!(self.action, Idle | Sit)
                || (matches!(self.action, LieDown | Sleep | WakeUp)
                    && self.sleep_timing().is_none()))
            && self.motion.settled()
            && !self.motion.resting()
            && !self.pursuit.active()
            && self.paws.drag_origin.is_none()
            && self.paws.queue.is_empty()
            && (pos - self.pursuit.position()).len() > 10.
            && let Some(runtime) = &self.behavior
            && runtime.personality().watch_secs > 0.
        {
            self.watch_until = Some(self.clock + f64::from(runtime.personality().watch_secs));
        }
        let jump =
            (pos - previous).len() > 150. && (self.clock - last > 0.07 || !self.pointer.moved);
        self.pointer.moved = true;
        if jump {
            self.pointer.samples.clear();
            self.shake.reset(pos, self.clock);
            if let Some(runtime) = &mut self.behavior {
                runtime.reset_circle();
            }
        } else if self.clock - last > 0.6 {
            self.shake.reset(previous, self.clock);
        }
        let threshold = match self.action {
            Sleep | LieDown => 5.,
            Sit => 3.5,
            _ => 2.5,
        };
        if drift > threshold {
            if let Some(runtime) = &mut self.behavior {
                runtime.resume_motion();
            }
            self.motion.cancel_turn();
            match self.action {
                Loading | Sit => self.start(Idle),
                LieDown if self.sleep_timing().is_none() && self.progress < SEATED + 0.12 => {
                    self.start(Idle)
                }
                Sleep | LieDown => {
                    self.fast_wake = drift > 26. && self.sleep_timing().is_none();
                    self.hop = if self.fast_wake && self.watch_until.is_none() {
                        0.3
                    } else {
                        0.
                    };
                    self.start(WakeUp);
                }
                WakeUp if drift > 26. && self.sleep_timing().is_none() => self.fast_wake = true,
                _ => {}
            }
            if self.action != WakeUp {
                self.reset_idle();
            }
        }
        let rising = self.action == WakeUp && self.sleep_timing().is_some();
        if (rising || matches!(self.action, Idle | Walk | Run))
            && self.clock >= self.cooldown
            && self.after_wake.is_none()
            && self.paws.drag_origin.is_none()
            && self.paws.queue.is_empty()
            && let Some(runtime) = &mut self.behavior
        {
            match runtime.circle_at(pos, self.clock) {
                // Two halves of an ellipse can resemble alternating strokes.
                1 => self.shake.reset(pos, self.clock),
                2 => {
                    if rising {
                        self.after_wake = Some(AfterWake::Circle);
                    } else {
                        self.react_to_circle();
                    }
                    return;
                }
                _ => {}
            }
        }
        if rising {
            return;
        }
        if self.dragging() && self.action != Stretch {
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

    fn react_to_circle(&mut self) {
        self.emit(Event::Circle);
        if self.behavior.as_ref().is_some_and(Runtime::playing_circle) {
            self.watch_until = None;
            self.shake.reset(self.pointer.pos, self.clock);
            let (x, y) = self.params.anchor_offset;
            self.pursuit.reset(self.motion.plant() - Point(x, y));
            self.pursuit.record(self.pointer.pos);
        }
    }

    fn dragging(&self) -> bool {
        self.paws
            .drag_origin
            .is_some_and(|p| (self.pointer.pos - p).len() > 10.)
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
        let defer =
            self.sleep_timing().is_some() && matches!(self.action, Sleep | LieDown | WakeUp);
        if defer {
            self.wake_for_input();
        }
        let waking = self.behavior.as_ref().and_then(|b| b.reaction);
        self.emit(match button {
            MouseButton::Left => Event::ClickLeft,
            MouseButton::Right => Event::ClickRight,
            MouseButton::Middle => Event::ClickMiddle,
        });
        self.reset_idle();
        self.motion.cancel_turn();
        if defer {
            // Resolve double-click timing at input time. Only the newest
            // gesture is played after rising, from the start of its clip.
            let clip = self
                .behavior
                .as_mut()
                .and_then(|b| std::mem::replace(&mut b.reaction, waking));
            self.after_wake = Some(AfterWake::Strike(strike, clip));
            return;
        }
        self.begin_strike(strike);
    }

    fn begin_strike(&mut self, strike: CatAction) {
        let scale = self.params.scale();
        // A skin with a slow sprint may need to approach even from rest.
        // Never shorten that trip by speeding up to meet the strike timer.
        let miss = self.motion.miss(self.target(), scale);
        let reachable =
            self.motion.movement.run.min(self.params.max_speed) * strike.duration() * HIT;
        if !self.action.is_striking()
            && self.paws.queue.is_empty()
            && (miss > reachable
                || !self.motion.resting()
                    && (self.target() - self.motion.pos).floor(scale).len()
                        > crate::PAW_REACH + 30.)
        {
            self.motion.dash_to_target();
        }
        if self.action == CatAction::Roll {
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
            if self.wheel.quiet > 0. && self.wheel.direction != 0. {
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

    fn finish_wake(&mut self) {
        let pending = self.after_wake.take();
        self.reset_idle();
        self.start(CatAction::Idle);
        match pending {
            Some(AfterWake::Circle) => self.react_to_circle(),
            Some(AfterWake::Scroll(amount)) => {
                self.wheel.quiet = 0.;
                self.scroll(amount);
            }
            Some(AfterWake::Strike(_, _)) if self.dragging() => self.start(CatAction::Stretch),
            Some(AfterWake::Strike(strike, clip)) => {
                if let Some(runtime) = &mut self.behavior {
                    runtime.reaction = clip;
                }
                self.begin_strike(strike);
            }
            None => {}
        }
    }

    fn advance_action(&mut self, dt: f32, speed: f32) {
        use CatAction::*;
        let settled_or_retreated = if self.follow.give_way_scale > 0.01 {
            self.motion.resting()
        } else {
            true
        };
        self.anim_time += dt;
        if self.action.is_striking() {
            self.strike(dt);
            return;
        }
        let timing = self.sleep_timing();
        let duration = match (self.action, timing) {
            (LieDown, Some(t)) => t.rest,
            (WakeUp, Some(t)) => t.wake,
            _ => self.action.duration(),
        };
        self.progress += dt / duration;
        match self.action {
            Idle | Walk | Run => {
                self.progress = self.progress.fract();
                if self.paws.drag_origin.is_none()
                    && self.paws.queue.is_empty()
                    && !self.pursuit.active()
                    && self.motion.settled()
                    && self.shake.center.is_none()
                    && settled_or_retreated
                {
                    // Turning toward the viewer is tied to disabling the
                    // step-aside retreat (`give_way_scale = 0`), so the two
                    // never fight over the resting yaw.
                    if self.follow.give_way_scale <= 0.01
                        && self.idle > 0.5
                        && !self.motion.resting()
                    {
                        self.motion
                            .turn_to_viewer(self.target(), self.params.scale());
                    }
                    if self.motion.settled()
                        && self.idle >= f64::from(self.params.sit_after_secs)
                        && !self.behavior.as_ref().is_some_and(Runtime::blocks_rest)
                    {
                        self.start(Sit);
                    }
                }
            }
            Sit if self.behavior.as_ref().is_some_and(Runtime::blocks_rest) => {
                // The sequence has its own clock. Once it ends, return to
                // the first frame of Sit without selecting another rule.
                self.anim_time = 0.;
                self.progress = 0.;
            }
            Sit if self.anim_time >= 0.2 && self.idle >= f64::from(self.params.idle_sleep_secs) => {
                self.start(LieDown)
            }
            LieDown if self.progress >= 1. => self.start(Sleep),
            WakeUp if timing.is_some() => {
                if self.progress >= 1. {
                    self.finish_wake();
                }
            }
            WakeUp => {
                let drift = (self.pointer.pos - self.pointer.resting_at).len();
                if speed > 260. && drift > 8. {
                    self.fast_wake = true;
                }
                if self.fast_wake {
                    self.progress += dt * (RISEN / 0.26 - 1. / WakeUp.duration());
                }
                let stand_only = self.fast_wake || self.after_wake.is_some();
                if self.progress >= if stand_only { RISEN } else { 1. } {
                    self.finish_wake();
                }
            }
            SpinFall | Purr360 => {
                self.reset_idle();
                if self.action == SpinFall {
                    self.motion.spin_turn(self.progress, dt, &self.params);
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
                    if self.action == Purr360 {
                        // The shake held the guide at the gesture's center.
                        // Catch up along a fresh route instead of teleporting
                        // to the latest sample when the gesture releases.
                        self.pursuit.reset(self.purr_origin);
                        self.pursuit.record(self.pointer.pos);
                    } else if (self.target() - self.motion.pos)
                        .floor(self.params.scale())
                        .len()
                        > crate::PAW_REACH + 30.
                    {
                        self.motion.dash_to_target();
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

    fn follows_close(&self) -> bool {
        self.follow.keeps_clearance()
    }

    /// In direct close follow, a pointer ahead of the cat can still be closer
    /// along the facing direction than the configured clearance (for example
    /// after an action pulled the cat in). The target then sits behind the
    /// cat; back away while keeping the facing instead of turning around.
    fn needs_back_off(&self, target: Point) -> bool {
        if !self.follows_close() {
            return false;
        }
        let scale = self.params.scale();
        let hotspot = self.motion.hotspot(scale);
        let facing = hotspot - self.motion.pos;
        let length = facing.len();
        if length <= 1e-4 {
            return false;
        }
        let direction = facing * (1. / length);
        let to_pointer = self.pointer.pos - hotspot;
        let distance = to_pointer.len();
        let forward = to_pointer.dot(direction);
        if distance > 0.5 && (!(forward > 0.) || forward < distance * 0.5) {
            return false;
        }
        let desired = keep_offset(facing, self.follow.keep_distance, self.motion.yaw, scale).len();
        forward < desired - 0.5 && (target - hotspot).dot(direction) < -0.5
    }

    /// Keep the live pointer outside the configured head and paw clearance
    /// even when the pursuit route stops short or has already been consumed.
    fn clear_pointer(&self, guide: Point, follow_away: Point, scale: f32) -> Point {
        if !self.follows_close() {
            return guide;
        }
        let keep = self.follow.keep_distance;
        let pointer = self.pointer.pos;
        let outside = self.motion.hotspot(scale) - pointer;
        let length = outside.len();
        if length <= 0.5 {
            return pointer + follow_away;
        }
        let away = outside * (1. / length);
        let wanted = keep_offset(away * -1., keep, self.motion.yaw, scale).len();
        if (guide - pointer).len() + 1e-3 >= wanted {
            return guide;
        }
        pointer + away * wanted
    }

    /// Choose a moving paw target independently of the gaze and click point.
    fn steer(&mut self, dt: f32, velocity: Point, hold: f32) -> (Point, Point) {
        use CatAction::*;
        let scale = self.params.scale();
        let pointer_speed = velocity.len();
        if pointer_speed > 0.05 {
            // Slow, slight movements are where small hand jitter would swing
            // the long head-clearance leash sideways. Smooth their heading
            // more; brisk moves keep a short response time.
            let tau = 0.15 + 0.55 * (1. - smooth(12., 90., pointer_speed));
            self.follow_velocity =
                self.follow_velocity + (velocity - self.follow_velocity) * ease(dt, tau);
        } else {
            self.follow_velocity =
                self.follow_velocity + (velocity - self.follow_velocity) * ease(dt, 0.10);
        }
        // Close follow treats the pointer clearance as the final step for
        // every action branch, including swipes, drags and gestures: the
        // target never lands on the pointer just because an action wants it.
        let follow_away = if self.follows_close() {
            let keep = self.follow.keep_distance;
            let wanted = if self.follow_velocity.len() > 0.3 {
                keep_offset(self.follow_velocity, keep, self.motion.yaw, scale)
            } else {
                let facing = self.motion.hotspot(scale) - self.motion.pos;
                keep_offset(facing, keep, self.motion.yaw, scale)
            };
            self.follow_offset =
                self.follow_offset + (wanted - self.follow_offset) * ease(dt, 0.22);
            self.follow_offset
        } else {
            Point::default()
        };
        self.pursuit.update_mood(
            dt,
            matches!(self.action, Sleep | LieDown),
            velocity.len() > 40. || self.action.is_striking(),
            self.follow.fatigue,
        );
        let pause = (self.params.sit_after_secs * 0.32).min(0.32) as f64;
        let arriving = self.pursuit.active()
            && self.pursuit.near_end(scale)
            && self.motion.gait != Run
            && self.motion.velocity.len() < 72. * scale.sqrt()
            && self
                .pointer
                .last_move
                .is_some_and(|time| self.clock - time > pause);
        if matches!(self.action, Idle | Walk | Run)
            && !self.motion.resting()
            && self.paws.drag_origin.is_none()
            && self.paws.queue.is_empty()
            && self.shake.center.is_none()
            && hold == 0.
            && (self.target() - self.motion.pos).len() < 100. * scale + self.follow_offset.len()
            && (arriving || (!self.pursuit.active() && self.idle > pause && self.motion.settled()))
        {
            if self.follow.give_way_scale > 0.01 {
                self.motion.step_aside(
                    self.pointer.pos,
                    scale,
                    self.params.max_speed,
                    self.follow.give_way_scale,
                );
                self.emit(Event::Retreat);
            }
        }
        let (guide, speed) = if self.motion.resting()
            || self.action.is_striking()
            || !self.paws.queue.is_empty()
            || matches!(self.action, Stretch | Purr360 | SpinFall)
            || hold > 0.
        {
            self.pursuit.reset(self.pointer.pos);
            if self.action == Purr360 {
                (self.purr_origin, Point::default())
            } else {
                (
                    self.motion.steady_target(self.pointer.pos) + follow_away,
                    velocity * (1. - hold),
                )
            }
        } else if self.motion.frozen {
            // A slow wake-up holds the feet in place. Keep the trail for
            // the first step after the stretch instead of running it unseen.
            (self.pursuit.position(), Point::default())
        } else if !self.follow.track_path {
            // Original close-follow feel: steer straight at the live pointer
            // instead of chasing a recorded route with room and energy pacing.
            self.pursuit.reset(self.pointer.pos);
            let guide = self.motion.steady_target(self.pointer.pos) + follow_away;
            (guide, velocity)
        } else {
            let personality = self
                .behavior
                .as_ref()
                .map(Runtime::personality)
                .unwrap_or_default();
            let (guide, pursuit_speed) = self.pursuit.advance(
                dt,
                &self.params,
                self.motion.movement,
                velocity.len(),
                personality,
                self.follow,
                self.motion.yaw,
            );
            if self.pursuit.active() {
                self.idle = 0.;
            }
            (self.clear_pointer(guide, follow_away, scale), pursuit_speed)
        };
        (self.target() + (guide - self.pointer.pos), speed)
    }

    fn tick(&mut self, dt: f32) {
        use CatAction::*;
        self.clock += f64::from(dt);
        if let Some(preview) = &mut self.preview {
            preview.elapsed += dt;
            if preview.elapsed >= preview.seconds {
                self.preview = None;
            }
        }
        if let Some(runtime) = &mut self.behavior {
            runtime.advance(dt);
        }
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
        let center = self.shake.center.filter(|center| {
            !matches!(self.action, Stretch | SpinFall | Purr360)
                && !self.action.is_striking()
                && (*center - self.pointer.pos).floor(scale).len()
                    <= 1.25 * self.shake.amplitude / scale + 40.
        });
        let hold = self.motion.steady(center, dt);
        if hold > 0. || !matches!(self.action, Idle | WakeUp) {
            self.watch_until = None;
        }
        let watching = self.watch_until.is_some_and(|until| self.clock <= until);
        let puzzled = self.behavior.as_ref().is_some_and(Runtime::playing_circle);
        if watching || puzzled {
            self.idle = 0.;
        } else if self.idle > 0.2 || self.pursuit.active() {
            self.watch_until = None;
        }
        self.motion.frozen = watching
            || puzzled
            || matches!(self.action, Sit | LieDown | Sleep | SpinFall)
            || (self.action == WakeUp && !self.fast_wake);
        let (target, speed) = self.steer(dt, velocity, hold);
        let back_off = self.needs_back_off(target);
        let focus = if puzzled {
            self.motion.pos
        } else {
            self.target()
        };
        // During a slow start the wake animation can play; the eyes
        // should already use the idle tracking pose rather than sleeping.
        let pose = if watching { Idle } else { self.action };
        self.motion
            .update(dt, &self.params, target, speed, focus, pose, back_off);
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
        if self.paws.drag_origin.is_none()
            && self.paws.queue.is_empty()
            && self.motion.retreat_pose().1.is_none()
            && matches!(self.action, Idle | Walk | Run | Sit | LieDown | Sleep)
            && self
                .behavior
                .as_mut()
                .is_some_and(|b| b.hover_due(self.idle))
        {
            self.emit(Event::Hover);
        }
        let threshold = if matches!(self.action, SpinFall | Purr360) {
            16.
        } else {
            70.
        };
        let visible = match self.dot_mode {
            DotMode::Off => false,
            DotMode::Always => true,
            DotMode::Smart => {
                !self.motion.resting() && self.motion.miss(self.target(), scale) > threshold
            }
        };
        self.dot_alpha += (u8::from(visible) as f32 - self.dot_alpha)
            * ease(dt, if visible { 0.10 } else { 0.06 });
        if !visible && self.dot_alpha < 0.02 {
            self.dot_alpha = 0.;
        }
    }

    pub fn snapshot(&self) -> RenderState {
        let m = &self.motion;
        let (retreat_probe, retreat_progress) = if self.action == CatAction::Walk {
            m.retreat_pose()
        } else {
            (0., None)
        };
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
            retreat_probe,
            retreat_progress,
            gait: m.gait,
            movement_mode: m.mode,
            stride_scale: m.stride.max(1.),
            lift: m.lift + 11. * (self.hop / 0.3 * PI).sin(),
            paw_offset: self.paw_offset().tuple(),
            roll_angle: self.wheel.turns * TAU,
            roll_direction: self.wheel.direction,
            action: self.action,
            reaction: self.behavior.as_ref().and_then(|b| b.reaction),
            preview: self.preview,
            anim_time: self.anim_time,
            wake_from_lie_down: self.wake_from_lie_down,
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
