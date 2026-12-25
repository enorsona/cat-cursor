use std::f32::consts::PI;

use serde::{Deserialize, Serialize};

/// 8 方向移动量化（用于外部精灵图映射及测试校验；矢量骨骼模式下同时支持 360° 连续偏航角）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Direction8 {
    #[default]
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NorthWest,
    North,
    NorthEast,
}

impl Direction8 {
    pub fn from_velocity(vx: f32, vy: f32) -> Self {
        let angle = vy.atan2(vx);
        Self::from_yaw(angle)
    }

    pub fn from_yaw(yaw: f32) -> Self {
        let mut normalized = yaw % (2.0 * PI);
        if normalized < 0.0 {
            normalized += 2.0 * PI;
        }
        let sector = ((normalized + PI / 8.0) / (PI / 4.0)).floor() as i32 % 8;
        match sector {
            0 => Self::East,
            1 => Self::SouthEast,
            2 => Self::South,
            3 => Self::SouthWest,
            4 => Self::West,
            5 => Self::NorthWest,
            6 => Self::North,
            _ => Self::NorthEast,
        }
    }

    pub const fn anim_key(self) -> &'static str {
        match self {
            Self::East => "move_e",
            Self::SouthEast => "move_se",
            Self::South => "move_s",
            Self::SouthWest => "move_sw",
            Self::West => "move_w",
            Self::NorthWest => "move_nw",
            Self::North => "move_n",
            Self::NorthEast => "move_ne",
        }
    }

    pub const fn row_index(self) -> u32 {
        match self {
            Self::East => 0,
            Self::SouthEast => 1,
            Self::South => 2,
            Self::SouthWest => 3,
            Self::West => 4,
            Self::NorthWest => 5,
            Self::North => 6,
            Self::NorthEast => 7,
        }
    }

    pub const fn is_left_facing(self) -> bool {
        matches!(self, Self::West | Self::SouthWest | Self::NorthWest)
    }
}

/// 内置可选猫咪皮肤预设
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CatCoat {
    #[default]
    Black,
    Orange,
    Tuxedo,
    Calico,
    Siamese,
    White,
}

impl CatCoat {
    pub const ALL: [Self; 6] = [
        Self::Black,
        Self::Orange,
        Self::Tuxedo,
        Self::Calico,
        Self::Siamese,
        Self::White,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::Orange => "orange",
            Self::Tuxedo => "tuxedo",
            Self::Calico => "calico",
            Self::Siamese => "siamese",
            Self::White => "white",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Black => "小黑猫（原版经典）",
            Self::Orange => "橘猫条纹（原版橘猫）",
            Self::Tuxedo => "奶牛猫（黑白礼服）",
            Self::Calico => "三花猫",
            Self::Siamese => "暹罗猫",
            Self::White => "白团子（异瞳）",
        }
    }

    pub fn from_name(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "orange" | "tabby" => Self::Orange,
            "tuxedo" | "cow" => Self::Tuxedo,
            "calico" | "tricolor" => Self::Calico,
            "siamese" => Self::Siamese,
            "white" => Self::White,
            _ => Self::Black,
        }
    }
}

/// 定位圆点显示策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DotMode {
    /// 完全隐藏定位球（系统光标可见时最清爽）
    #[default]
    Off,
    /// 智能淡入：平时隐藏，仅在小猫大幅落后（>70px）或转圈晕眩时柔和淡入三层定位环
    Smart,
    /// 常驻高对比度白芯黑边圆点（适合配合隐藏系统光标使用）
    Always,
}

impl DotMode {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Off => "关闭（推荐，不遮挡系统光标）",
            Self::Smart => "智能淡入（小猫落后时提示）",
            Self::Always => "常驻高对比度圆点",
        }
    }
}

/// 丰富的猫咪行为状态机（对标 cat-cursor-xi.vercel.app）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CatAction {
    #[default]
    Idle,
    Sit,
    LieDown,
    Sleep,
    WakeUp,
    Walk,
    Run,
    PawLeft,
    PawRight,
    PawBoth,
    Roll,
    Purr360,
    SpinFall,
}

impl CatAction {
    pub fn anim_key(self, dir: Direction8) -> &'static str {
        match self {
            Self::Walk | Self::Run => dir.anim_key(),
            Self::Idle | Self::Sit | Self::WakeUp => "idle",
            Self::LieDown | Self::Sleep => "rest",
            Self::PawLeft => "click_left",
            Self::PawRight => "click_right",
            Self::PawBoth => "click_middle",
            Self::Roll => "scroll_up",
            Self::Purr360 | Self::SpinFall => "shake",
        }
    }

    pub const fn is_resting(self) -> bool {
        matches!(self, Self::LieDown | Self::Sleep)
    }
}
