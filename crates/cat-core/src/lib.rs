mod behavior;
mod circle;
mod controller;
pub mod i18n;
pub mod input;
mod motion;
mod movement;
mod pursuit;
mod shake;
pub mod sprite;
pub mod state;

pub use behavior::{Behavior, Reaction};
pub use controller::CatWorld;
pub use input::{GlobalInput, MouseButton};
pub use movement::{FollowTuning, MovementMode, MovementProfile};
pub use sprite::{AnimationSpec, FrameUv, SpriteSheetMeta};
pub use state::{CatAction, CatCoat, Direction8, DotMode};

use serde::{Deserialize, Serialize};

/// 网页桌面尺寸下每模型单位对应的逻辑像素数。
pub const MODEL_SCALE: f32 = 1.16;
/// 22° 正交俯视时地面纵向投影的缩短比例。
pub const ELEV_SIN: f32 = 0.374_606_6;
/// 22° 正交俯视时高度方向的投影比例。
pub const ELEV_COS: f32 = 0.927_183_9;
/// 从身体地面原点到拍击落点，包括爪尖长度。
pub const PAW_REACH: f32 = 41.8;

/// 涟漪的逻辑坐标、归一化进度和相对大小。
pub type Ripple = ((f32, f32), f32, f32);

/// 弹簧物理与交互触发参数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicsParams {
    /// 在光标目标点上叠加的偏移（逻辑像素）
    pub anchor_offset: (f32, f32),
    /// 与渲染器相同的缩放倍数，用于计算落爪点
    #[serde(default = "default_scale")]
    pub cat_scale: f32,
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

fn default_scale() -> f32 {
    1.0
}

impl Default for PhysicsParams {
    fn default() -> Self {
        Self {
            anchor_offset: (0.0, 0.0),
            cat_scale: default_scale(),
            spring_stiffness: 170.0,
            spring_damping: 20.5,
            max_speed: 9000.0,
            walk_speed_on: 20.0,
            walk_speed_off: 9.0,
            run_speed_on: 185.0,
            sit_after_secs: 1.0,
            idle_sleep_secs: 2.2,
        }
    }
}

/// A temporary named clip shared by both renderers, independent of input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewClip {
    name: [u8; 64],
    len: u8,
    pub elapsed: f32,
    seconds: f32,
}

impl PreviewClip {
    pub fn name(&self) -> &str {
        std::str::from_utf8(&self.name[..self.len as usize]).expect("preview name came from &str")
    }
}

/// 交给渲染层的每帧完整姿态与物理状态快照
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderState {
    /// 系统真实光标逻辑坐标（严格零延迟对齐）
    pub cursor_pos: (f32, f32),
    /// 是否已经收到过光标坐标
    pub has_cursor: bool,
    /// 猫咪地面原点的逻辑坐标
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
    /// 头部相对身体的预判偏航角，正值朝猫咪左侧
    pub head_yaw: f32,
    /// 眨眼开合度（0.0=闭眼，1.0=全睁）
    pub eye_open: f32,
    /// 步态相位（随行走/奔跑位移累加，保证脚步不打滑）
    pub gait_phase: f32,
    /// 后脚试探地面的程度，落脚后渐渐过渡到倒步。
    pub retreat_probe: f32,
    /// 退避已经走完的距离比例，探脚时为零，正常行走或停稳时为空。
    pub retreat_progress: Option<f32>,
    /// 前爪拍击、拖动时底层的步态
    pub gait: CatAction,
    /// 当前皮肤的移动速度档位。
    pub movement_mode: MovementMode,
    /// 加速时的步幅伸缩倍数
    pub stride_scale: f32,
    /// 急转、冲刺和快速唤醒的额外抬升量（模型单位）
    pub lift: f32,
    /// 落爪瞄准目标的局部横向和前向修正（模型单位）
    pub paw_offset: (f32, f32),
    /// 滚轮滚动累计角度（弧度）
    pub roll_angle: f32,
    /// 滚动方向（向上为负，向下为正）
    pub roll_direction: f32,
    /// 当前动作状态
    pub action: CatAction,
    /// 自定义角色的动画覆盖，不改变物理动作。
    pub reaction: Option<Reaction>,
    pub preview: Option<PreviewClip>,
    /// 当前动作已持续时间（秒）
    pub anim_time: f32,
    /// 正在起身且此前趴到一半时，记录被打断的趴下动作已播放的秒数。
    pub wake_from_lie_down: Option<f32>,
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
    /// 连击时同时扩散的波纹，最新一次在前
    pub ripples: [Option<Ripple>; 4],
    /// 是否显示猫咪
    pub show_cat: bool,
    /// 是否显示定位球（兼容旧字段，等价于 dot_mode != DotMode::Off && dot_alpha > 0）
    pub show_dot: bool,
    /// 当前选中的内置皮肤预设
    pub coat: CatCoat,
}

#[cfg(test)]
mod tests;
