pub mod input;
pub mod sprite;
pub mod state;

pub use input::{GlobalInput, MouseButton};
pub use sprite::{AnimationSpec, FrameUv, SpriteSheetMeta};
pub use state::{CatAction, CatCoat, Direction8, DotMode};

use std::collections::VecDeque;
use std::f32::consts::PI;

use serde::{Deserialize, Serialize};

/// 弹簧物理与交互触发参数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicsParams {
    /// 猫咪中心相对于真实光标定位点的默认锚点偏移（逻辑像素）
    pub anchor_offset: (f32, f32),
    /// 弹簧刚度系数 k
    pub spring_stiffness: f32,
    /// 弹簧阻尼系数 c
    pub spring_damping: f32,
    /// 最大追踪速度（逻辑像素/秒）
    pub max_speed: f32,
    /// 进入行走态的速度阈值（逻辑像素/秒）
    pub walk_speed_on: f32,
    /// 退出行走态的速度阈值（滞回避免抖动）
    pub walk_speed_off: f32,
    /// 进入奔跑态的速度阈值（逻辑像素/秒）
    pub run_speed_on: f32,
    /// 静止多少秒后坐下
    pub sit_after_secs: f32,
    /// 静止多少秒后趴下入睡
    pub idle_sleep_secs: f32,
}

impl Default for PhysicsParams {
    fn default() -> Self {
        Self {
            anchor_offset: (30.0, 30.0),
            spring_stiffness: 170.0,
            spring_damping: 20.5,
            max_speed: 2600.0,
            walk_speed_on: 24.0,
            walk_speed_off: 11.0,
            run_speed_on: 240.0,
            sit_after_secs: 1.8,
            idle_sleep_secs: 5.5,
        }
    }
}

/// 交给渲染层的每帧完整姿态与物理状态快照
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderState {
    /// 系统真实光标逻辑坐标（严格零延迟对齐）
    pub cursor_pos: (f32, f32),
    /// 是否已经收到过光标坐标
    pub has_cursor: bool,
    /// 猫咪渲染中心逻辑坐标
    pub cat_pos: (f32, f32),
    /// 猫咪当前速度（逻辑像素/秒）
    pub cat_vel: (f32, f32),
    /// 连续 360° 偏航角（弧度：0=右/+X，PI/2=下/+Y，PI=左/-X，-PI/2=上/-Y）
    pub yaw: f32,
    /// 8 方向量化朝向
    pub direction: Direction8,
    /// 转向时的平滑角速度与侧倾角（驱动身体压弯与耳朵甩动）
    pub bank_roll: f32,
    /// 加速/减速时的前倾/后仰（弧度）
    pub body_pitch: f32,
    /// 二次弹簧驱动的尾巴横摆偏移（-1.0..=1.0）
    pub tail_sway: f32,
    /// 眼睛注视目标偏移（-1.0..=1.0）
    pub eye_look: (f32, f32),
    /// 眨眼开合度（0.0=闭眼，1.0=全睁）
    pub eye_open: f32,
    /// 步态相位（随行走/奔跑位移累加，保证脚步不打滑）
    pub gait_phase: f32,
    /// 滚轮滚动累计角度（弧度）
    pub roll_angle: f32,
    /// 当前动作状态
    pub action: CatAction,
    /// 当前动作已持续时间（秒）
    pub anim_time: f32,
    /// 动作归一化进度（0.0..=1.0，用于一次性动作过渡）
    pub action_progress: f32,
    /// 全局累计运行时间（秒，用于呼吸/粒子平滑循环）
    pub total_time: f32,
    /// 智能定位球当前淡入淡出透明度（0.0..=1.0）
    pub dot_alpha: f32,
    /// 当前定位球模式
    pub dot_mode: DotMode,
    /// 点击地面涟漪位置与归一化进度（None 表示当前无涟漪）
    pub click_ripple: Option<((f32, f32), f32)>,
    /// 是否显示猫咪
    pub show_cat: bool,
    /// 是否显示定位球（兼容旧字段，等价于 dot_mode != DotMode::Off && dot_alpha > 0）
    pub show_dot: bool,
    /// 当前选中的内置皮肤预设
    pub coat: CatCoat,
}

#[derive(Debug, Clone, Copy)]
struct ShakeStroke {
    time: f32,
    length: f32,
    speed: f32,
}

/// 双档摇晃检测器：区分「轻柔摇晃（触发咕噜360°转圈+爱心）」与「剧烈甩动（触发腾空晕眩倒地+星星）」
#[derive(Debug, Clone)]
struct ShakeDetector {
    strokes: VecDeque<ShakeStroke>,
    accum_dir: (f32, f32),
    accum_len: f32,
    stroke_start_t: f32,
    last_trigger_t: f32,
}

impl Default for ShakeDetector {
    fn default() -> Self {
        Self {
            strokes: VecDeque::new(),
            accum_dir: (0.0, 0.0),
            accum_len: 0.0,
            stroke_start_t: 0.0,
            last_trigger_t: -10.0,
        }
    }
}

impl ShakeDetector {
    fn feed(&mut self, now: f32, dx: f32, dy: f32) -> Option<CatAction> {
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < 2.0 {
            return None;
        }
        let dir = (dx / dist, dy / dist);

        // 清理 2.2 秒之前的旧笔划
        while self.strokes.front().is_some_and(|s| now - s.time > 2.2) {
            self.strokes.pop_front();
        }

        let prev_len_sq = self.accum_dir.0 * self.accum_dir.0 + self.accum_dir.1 * self.accum_dir.1;
        if prev_len_sq < 0.25 {
            self.accum_dir = dir;
            self.accum_len = dist;
            self.stroke_start_t = now;
            return None;
        }

        let dot = dir.0 * self.accum_dir.0 + dir.1 * self.accum_dir.1;
        if dot > -0.35 {
            self.accum_len += dist;
            // 平滑更新当前笔划主方向
            let nx = self.accum_dir.0 * 0.7 + dir.0 * 0.3;
            let ny = self.accum_dir.1 * 0.7 + dir.1 * 0.3;
            let nl = (nx * nx + ny * ny).sqrt().max(1e-4);
            self.accum_dir = (nx / nl, ny / nl);
            return None;
        }

        // 发生折返：记录刚才完成的一段笔划
        let elapsed = (now - self.stroke_start_t).max(0.016);
        let speed = self.accum_len / elapsed;
        if self.accum_len >= 12.0 {
            self.strokes.push_back(ShakeStroke {
                time: now,
                length: self.accum_len,
                speed,
            });
        }
        self.accum_dir = dir;
        self.accum_len = dist;
        self.stroke_start_t = now;

        // 冷却期避免连环误触
        if now - self.last_trigger_t < 1.2 {
            return None;
        }

        // 1. 剧烈甩动判定：1.0 秒内 >= 4 次折返，平均幅度 >= 55px，平均速度 >= 950px/s
        let hard_strokes: Vec<&ShakeStroke> = self
            .strokes
            .iter()
            .filter(|s| now - s.time <= 1.0 && s.length >= 42.0 && s.speed >= 420.0)
            .collect();
        if hard_strokes.len() >= 4 {
            let avg_len = hard_strokes.iter().map(|s| s.length).sum::<f32>() / hard_strokes.len() as f32;
            let avg_spd = hard_strokes.iter().map(|s| s.speed).sum::<f32>() / hard_strokes.len() as f32;
            if avg_len >= 55.0 && avg_spd >= 950.0 {
                self.strokes.clear();
                self.last_trigger_t = now;
                return Some(CatAction::SpinFall);
            }
        }

        // 2. 轻柔摇晃判定：2.0 秒内 >= 4 次中速折返（速度 120..950px/s，幅度 18..220px）
        let soft_strokes: Vec<&ShakeStroke> = self
            .strokes
            .iter()
            .filter(|s| now - s.time <= 2.0 && (18.0..=240.0).contains(&s.length) && (120.0..950.0).contains(&s.speed))
            .collect();
        if soft_strokes.len() >= 4 {
            self.strokes.clear();
            self.last_trigger_t = now;
            return Some(CatAction::Purr360);
        }

        None
    }
}

fn wrap_angle(mut a: f32) -> f32 {
    while a > PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

/// 跨平台核心世界状态
#[derive(Debug, Clone)]
pub struct CatWorld {
    pub params: PhysicsParams,
    pub show_cat: bool,
    pub dot_mode: DotMode,
    pub coat: CatCoat,

    cursor_pos: (f32, f32),
    has_cursor: bool,
    cat_pos: (f32, f32),
    cat_vel: (f32, f32),

    yaw: f32,
    yaw_vel: f32,
    bank_roll: f32,
    body_pitch: f32,
    tail_sway: f32,
    tail_sway_vel: f32,
    eye_look: (f32, f32),
    blink_timer: f32,
    blink_duration: f32,
    gait_phase: f32,

    roll_angle: f32,
    roll_vel: f32,

    direction: Direction8,
    action: CatAction,
    action_lock_timer: f32,
    action_lock_total: f32,
    idle_elapsed: f32,
    anim_time: f32,
    total_time: f32,

    dot_alpha: f32,
    click_ripple: Option<((f32, f32), f32)>,
    shake: ShakeDetector,
}

impl CatWorld {
    pub fn new(params: PhysicsParams) -> Self {
        Self {
            cat_pos: params.anchor_offset,
            params,
            show_cat: true,
            dot_mode: DotMode::Off,
            coat: CatCoat::Black,
            cursor_pos: (0.0, 0.0),
            has_cursor: false,
            cat_vel: (0.0, 0.0),
            yaw: 0.45,
            yaw_vel: 0.0,
            bank_roll: 0.0,
            body_pitch: 0.0,
            tail_sway: 0.0,
            tail_sway_vel: 0.0,
            eye_look: (0.0, 0.0),
            blink_timer: 2.6,
            blink_duration: 0.0,
            gait_phase: 0.0,
            roll_angle: 0.0,
            roll_vel: 0.0,
            direction: Direction8::East,
            action: CatAction::Idle,
            action_lock_timer: 0.0,
            action_lock_total: 0.0,
            idle_elapsed: 0.0,
            anim_time: 0.0,
            total_time: 0.0,
            dot_alpha: 0.0,
            click_ripple: None,
            shake: ShakeDetector::default(),
        }
    }

    pub fn push_input(&mut self, input: GlobalInput) {
        match input {
            GlobalInput::PointerMove { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                if !self.has_cursor {
                    self.cursor_pos = (x, y);
                    self.cat_pos = (
                        x + self.params.anchor_offset.0,
                        y + self.params.anchor_offset.1,
                    );
                    self.cat_vel = (0.0, 0.0);
                    self.has_cursor = true;
                    return;
                }

                let dx = x - self.cursor_pos.0;
                let dy = y - self.cursor_pos.1;
                let dist = (dx * dx + dy * dy).sqrt();
                self.cursor_pos = (x, y);

                if dist > 0.5 {
                    self.idle_elapsed = 0.0;
                    if self.action.is_resting() && dist > 4.0 {
                        self.set_action(CatAction::WakeUp, 0.45);
                    }
                    if let Some(shake_action) = self.shake.feed(self.total_time, dx, dy) {
                        match shake_action {
                            CatAction::SpinFall => self.set_action(CatAction::SpinFall, 2.2),
                            CatAction::Purr360 => self.set_action(CatAction::Purr360, 1.8),
                            _ => {}
                        }
                    }
                }
            }
            GlobalInput::MouseDown(btn) => {
                self.idle_elapsed = 0.0;
                self.click_ripple = Some((self.cursor_pos, 0.0));
                // 点击时立刻微调面向指向点击位置
                let to_x = self.cursor_pos.0 - self.cat_pos.0;
                let to_y = self.cursor_pos.1 - self.cat_pos.1;
                if to_x * to_x + to_y * to_y > 9.0 {
                    self.yaw = to_y.atan2(to_x);
                    self.direction = Direction8::from_yaw(self.yaw);
                }
                match btn {
                    MouseButton::Left => self.set_action(CatAction::PawLeft, 0.36),
                    MouseButton::Right => self.set_action(CatAction::PawRight, 0.38),
                    MouseButton::Middle => self.set_action(CatAction::PawBoth, 0.46),
                }
            }
            GlobalInput::MouseUp(_) => {}
            GlobalInput::Scroll { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    self.idle_elapsed = 0.0;
                    let dir = delta_y.signum();
                    self.roll_vel = (self.roll_vel + dir * 9.5).clamp(-22.0, 22.0);
                    self.set_action(CatAction::Roll, 0.52);
                }
            }
        }
    }

    fn set_action(&mut self, next: CatAction, lock_secs: f32) {
        if self.action != next {
            self.action = next;
            self.anim_time = 0.0;
        } else if lock_secs > 0.0 && next != CatAction::Roll {
            self.anim_time = 0.0;
        }
        if lock_secs > 0.0 {
            self.action_lock_timer = lock_secs;
            self.action_lock_total = lock_secs;
        } else {
            self.action_lock_timer = 0.0;
            self.action_lock_total = 0.0;
        }
    }

    pub fn step(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.05) } else { 0.0 };
        if dt <= 0.0 {
            return;
        }

        self.total_time += dt;
        self.anim_time += dt;

        // 1. 弹簧阻尼追随：目标为 cursor_pos + anchor_offset
        let target_x = self.cursor_pos.0 + self.params.anchor_offset.0;
        let target_y = self.cursor_pos.1 + self.params.anchor_offset.1;

        let prev_vx = self.cat_vel.0;
        let prev_vy = self.cat_vel.1;

        let substeps = ((dt / (1.0 / 120.0)).ceil() as u32).clamp(1, 8);
        let sub_dt = dt / substeps as f32;
        for _ in 0..substeps {
            let dx = target_x - self.cat_pos.0;
            let dy = target_y - self.cat_pos.1;
            let ax = dx * self.params.spring_stiffness - self.cat_vel.0 * self.params.spring_damping;
            let ay = dy * self.params.spring_stiffness - self.cat_vel.1 * self.params.spring_damping;
            self.cat_vel.0 += ax * sub_dt;
            self.cat_vel.1 += ay * sub_dt;
            let spd = (self.cat_vel.0 * self.cat_vel.0 + self.cat_vel.1 * self.cat_vel.1).sqrt();
            if spd > self.params.max_speed {
                let s = self.params.max_speed / spd;
                self.cat_vel.0 *= s;
                self.cat_vel.1 *= s;
            }
            self.cat_pos.0 += self.cat_vel.0 * sub_dt;
            self.cat_pos.1 += self.cat_vel.1 * sub_dt;
        }

        let speed = (self.cat_vel.0 * self.cat_vel.0 + self.cat_vel.1 * self.cat_vel.1).sqrt();
        let dist_to_target =
            ((target_x - self.cat_pos.0).powi(2) + (target_y - self.cat_pos.1).powi(2)).sqrt();
        let dist_to_cursor = ((self.cursor_pos.0 - self.cat_pos.0).powi(2)
            + (self.cursor_pos.1 - self.cat_pos.1).powi(2))
        .sqrt();

        // 2. 连续 360° 平滑转向（角速度弹簧 + 侧倾压弯）
        let prev_yaw = self.yaw;
        if speed > 18.0 {
            let target_yaw = self.cat_vel.1.atan2(self.cat_vel.0);
            let diff = wrap_angle(target_yaw - self.yaw);
            let turn_rate = 14.0 * dt;
            self.yaw = wrap_angle(self.yaw + diff * turn_rate.min(1.0));
            self.direction = Direction8::from_yaw(self.yaw);
        }
        self.yaw_vel = wrap_angle(self.yaw - prev_yaw) / dt;

        // 二次弹簧：侧倾与前仰后倾
        let target_bank = (self.yaw_vel * 0.045).clamp(-0.32, 0.32);
        self.bank_roll += (target_bank - self.bank_roll) * (1.0 - (-dt * 14.0).exp());

        let accel_fwd = ((self.cat_vel.0 - prev_vx) * self.yaw.cos()
            + (self.cat_vel.1 - prev_vy) * self.yaw.sin())
            / dt;
        let target_pitch = (accel_fwd * 0.00018).clamp(-0.22, 0.22);
        self.body_pitch += (target_pitch - self.body_pitch) * (1.0 - (-dt * 12.0).exp());

        // 二次弹簧：12 节尾巴的惯性横摆（stiffness 210, damping 13）
        let tail_target = (-self.yaw_vel * 0.14).clamp(-1.0, 1.0);
        let tail_acc = (tail_target - self.tail_sway) * 210.0 - self.tail_sway_vel * 13.0;
        self.tail_sway_vel += tail_acc * dt;
        self.tail_sway = (self.tail_sway + self.tail_sway_vel * dt).clamp(-1.3, 1.3);

        // 眼睛注视目标提前量
        let to_cx = self.cursor_pos.0 - self.cat_pos.0;
        let to_cy = self.cursor_pos.1 - self.cat_pos.1;
        let look_target_x = (to_cx / 180.0).clamp(-1.0, 1.0);
        let look_target_y = (to_cy / 180.0).clamp(-1.0, 1.0);
        let look_blend = 1.0 - (-dt * 10.0).exp();
        self.eye_look.0 += (look_target_x - self.eye_look.0) * look_blend;
        self.eye_look.1 += (look_target_y - self.eye_look.1) * look_blend;

        // 自然眨眼周期
        if self.blink_duration > 0.0 {
            self.blink_duration = (self.blink_duration - dt).max(0.0);
        } else {
            self.blink_timer -= dt;
            if self.blink_timer <= 0.0 {
                self.blink_duration = 0.14;
                // 伪随机 2.4s..4.8s 间隔
                let frac = (self.total_time * 1.618).fract();
                self.blink_timer = 2.4 + frac * 2.4;
            }
        }

        // 步态相位推进（跟移动速度成正比，步频自然不滑步）
        if speed > 8.0 {
            let stride = if self.action == CatAction::Run { 0.048 } else { 0.068 };
            self.gait_phase = (self.gait_phase + speed * dt * stride) % (2.0 * PI);
        }

        // 滚轮滚动惯性阻尼
        if self.action == CatAction::Roll {
            self.roll_angle += self.roll_vel * dt;
            self.roll_vel *= (-dt * 3.2).exp();
        } else {
            self.roll_vel = 0.0;
        }

        // 点击涟漪推进
        if let Some((pos, prog)) = self.click_ripple {
            let next = prog + dt * 2.6;
            self.click_ripple = if next >= 1.0 { None } else { Some((pos, next)) };
        }

        // 智能定位球透明度平滑过渡（参考 cat-cursor-xi: >70px 或转圈时淡入，追上后淡出）
        let target_dot_alpha = match self.dot_mode {
            DotMode::Off => 0.0,
            DotMode::Always => 1.0,
            DotMode::Smart => {
                let threshold = if matches!(self.action, CatAction::SpinFall | CatAction::Purr360) {
                    18.0
                } else {
                    72.0
                };
                if self.has_cursor && dist_to_cursor > threshold {
                    1.0
                } else {
                    0.0
                }
            }
        };
        let tau = if target_dot_alpha > self.dot_alpha { 0.10 } else { 0.06 };
        self.dot_alpha += (target_dot_alpha - self.dot_alpha) * (1.0 - (-dt / tau).exp());
        if self.dot_alpha < 0.005 {
            self.dot_alpha = 0.0;
        }

        // 3. 状态机转移
        if self.action_lock_timer > 0.0 {
            self.action_lock_timer = (self.action_lock_timer - dt).max(0.0);
            if self.action_lock_timer > 0.0 {
                return;
            }
            // 锁定期结束后若在 LieDown 则进入 Sleep
            if self.action == CatAction::LieDown {
                self.action = CatAction::Sleep;
                self.anim_time = 0.0;
                return;
            }
        }

        let moving = match self.action {
            CatAction::Walk | CatAction::Run => {
                speed >= self.params.walk_speed_off || dist_to_target > 7.0
            }
            _ => speed >= self.params.walk_speed_on || dist_to_target > 10.0,
        };

        if moving {
            self.idle_elapsed = 0.0;
            let next = if speed >= self.params.run_speed_on || dist_to_target > 140.0 {
                CatAction::Run
            } else {
                CatAction::Walk
            };
            if self.action != next {
                self.action = next;
                self.anim_time = 0.0;
            }
        } else {
            self.idle_elapsed += dt;
            if self.idle_elapsed >= self.params.idle_sleep_secs {
                if self.action != CatAction::Sleep && self.action != CatAction::LieDown {
                    self.set_action(CatAction::LieDown, 0.85);
                }
            } else if self.idle_elapsed >= self.params.sit_after_secs {
                if self.action != CatAction::Sit {
                    self.action = CatAction::Sit;
                    self.anim_time = 0.0;
                }
            } else if self.action != CatAction::Idle {
                self.action = CatAction::Idle;
                self.anim_time = 0.0;
            }
        }
    }

    pub fn snapshot(&self) -> RenderState {
        let eye_open = if self.blink_duration > 0.0 {
            let t = self.blink_duration / 0.14;
            ((t - 0.5).abs() * 2.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let action_progress = if self.action_lock_total > 0.0 {
            (1.0 - self.action_lock_timer / self.action_lock_total).clamp(0.0, 1.0)
        } else {
            0.0
        };
        RenderState {
            cursor_pos: self.cursor_pos,
            has_cursor: self.has_cursor,
            cat_pos: self.cat_pos,
            cat_vel: self.cat_vel,
            yaw: self.yaw,
            direction: self.direction,
            bank_roll: self.bank_roll,
            body_pitch: self.body_pitch,
            tail_sway: self.tail_sway,
            eye_look: self.eye_look,
            eye_open,
            gait_phase: self.gait_phase,
            roll_angle: self.roll_angle,
            action: self.action,
            anim_time: self.anim_time,
            action_progress,
            total_time: self.total_time,
            dot_alpha: self.dot_alpha,
            dot_mode: self.dot_mode,
            click_ripple: self.click_ripple,
            show_cat: self.show_cat,
            show_dot: self.dot_mode != DotMode::Off && self.dot_alpha > 0.01,
            coat: self.coat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_dot_aligns_immediately_and_cat_converges_with_offset() {
        let mut world = CatWorld::new(PhysicsParams::default());
        world.push_input(GlobalInput::PointerMove { x: 100.0, y: 200.0 });
        let s0 = world.snapshot();
        assert!(s0.has_cursor);
        assert_eq!(s0.cursor_pos, (100.0, 200.0));
        assert_eq!(s0.cat_pos, (130.0, 230.0));

        world.push_input(GlobalInput::PointerMove { x: 500.0, y: 400.0 });
        let s1 = world.snapshot();
        assert_eq!(s1.cursor_pos, (500.0, 400.0));
        assert!(s1.cat_pos.0 < 200.0);

        for _ in 0..180 {
            world.step(1.0 / 60.0);
        }
        let s2 = world.snapshot();
        assert!((s2.cat_pos.0 - 530.0).abs() < 0.8, "x={}", s2.cat_pos.0);
        assert!((s2.cat_pos.1 - 430.0).abs() < 0.8, "y={}", s2.cat_pos.1);
    }

    #[test]
    fn direction8_quantization_covers_all_eight_sectors() {
        assert_eq!(Direction8::from_velocity(10.0, 0.0), Direction8::East);
        assert_eq!(Direction8::from_velocity(10.0, 10.0), Direction8::SouthEast);
        assert_eq!(Direction8::from_velocity(0.0, 10.0), Direction8::South);
        assert_eq!(Direction8::from_velocity(-10.0, 10.0), Direction8::SouthWest);
        assert_eq!(Direction8::from_velocity(-10.0, 0.0), Direction8::West);
        assert_eq!(Direction8::from_velocity(-10.0, -10.0), Direction8::NorthWest);
        assert_eq!(Direction8::from_velocity(0.0, -10.0), Direction8::North);
        assert_eq!(Direction8::from_velocity(10.0, -10.0), Direction8::NorthEast);
    }

    #[test]
    fn clicks_scroll_and_recovery_work() {
        let mut world = CatWorld::new(PhysicsParams::default());
        world.push_input(GlobalInput::PointerMove { x: 100.0, y: 100.0 });

        world.push_input(GlobalInput::MouseDown(MouseButton::Left));
        assert_eq!(world.snapshot().action, CatAction::PawLeft);
        assert!(world.snapshot().click_ripple.is_some());

        world.push_input(GlobalInput::MouseDown(MouseButton::Right));
        assert_eq!(world.snapshot().action, CatAction::PawRight);

        world.push_input(GlobalInput::MouseDown(MouseButton::Middle));
        assert_eq!(world.snapshot().action, CatAction::PawBoth);

        world.push_input(GlobalInput::Scroll { delta_x: 0.0, delta_y: 1.0 });
        assert_eq!(world.snapshot().action, CatAction::Roll);

        for _ in 0..50 {
            world.step(1.0 / 60.0);
        }
        assert_eq!(world.snapshot().action, CatAction::Idle);
    }

    #[test]
    fn hard_shake_triggers_spinfall_and_gentle_shake_triggers_purr() {
        let mut world = CatWorld::new(PhysicsParams::default());
        world.push_input(GlobalInput::PointerMove { x: 300.0, y: 300.0 });
        for i in 0..7 {
            let x = if i % 2 == 0 { 440.0 } else { 200.0 };
            world.push_input(GlobalInput::PointerMove { x, y: 300.0 });
            world.step(0.04);
        }
        assert_eq!(world.snapshot().action, CatAction::SpinFall);

        // 轻柔慢摇触发 Purr360
        let mut gentle = CatWorld::new(PhysicsParams::default());
        gentle.push_input(GlobalInput::PointerMove { x: 300.0, y: 300.0 });
        for i in 0..7 {
            let x = if i % 2 == 0 { 360.0 } else { 260.0 };
            gentle.push_input(GlobalInput::PointerMove { x, y: 300.0 });
            for _ in 0..14 {
                gentle.step(1.0 / 60.0);
            }
        }
        assert_eq!(gentle.snapshot().action, CatAction::Purr360);
    }

    #[test]
    fn idle_progresses_sit_liedown_sleep_and_wakes_up() {
        let params = PhysicsParams {
            sit_after_secs: 0.5,
            idle_sleep_secs: 1.2,
            ..Default::default()
        };
        let mut world = CatWorld::new(params);
        world.push_input(GlobalInput::PointerMove { x: 50.0, y: 50.0 });

        for _ in 0..45 {
            world.step(1.0 / 60.0);
        }
        assert_eq!(world.snapshot().action, CatAction::Sit);

        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        assert_eq!(world.snapshot().action, CatAction::Sleep);

        world.push_input(GlobalInput::PointerMove { x: 90.0, y: 50.0 });
        assert_eq!(world.snapshot().action, CatAction::WakeUp);
    }

    #[test]
    fn smart_dot_fades_in_when_cat_lags_and_fades_out_when_settled() {
        let mut world = CatWorld::new(PhysicsParams::default());
        world.dot_mode = DotMode::Smart;
        world.push_input(GlobalInput::PointerMove { x: 100.0, y: 100.0 });
        world.step(1.0 / 60.0);
        assert_eq!(world.snapshot().dot_alpha, 0.0);

        world.push_input(GlobalInput::PointerMove { x: 600.0, y: 100.0 });
        for _ in 0..5 {
            world.step(1.0 / 60.0);
        }
        assert!(world.snapshot().dot_alpha > 0.3);

        for _ in 0..240 {
            world.step(1.0 / 60.0);
        }
        assert!(world.snapshot().dot_alpha < 0.05);
    }

    #[test]
    fn sprite_sheet_uv_and_serde_roundtrip() {
        let meta = SpriteSheetMeta::builtin_default();
        let uv = meta.resolve_frame(CatAction::Walk, Direction8::NorthWest, 0.25);
        assert!(uv.u0 >= 0.0 && uv.u1 <= 1.0 && uv.u1 > uv.u0);
        assert!(uv.v0 >= 0.0 && uv.v1 <= 1.0 && uv.v1 > uv.v0);

        let toml_text = toml::to_string(&meta).unwrap();
        let from_toml = SpriteSheetMeta::from_toml_str(&toml_text).unwrap();
        assert_eq!(from_toml.frame_width, 64);

        let json_text = serde_json::to_string(&meta).unwrap();
        let from_json = SpriteSheetMeta::from_json_str(&json_text).unwrap();
        assert_eq!(from_json.sheet_height, 960);
    }
}
