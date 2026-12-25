use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::state::{CatAction, Direction8};

/// 单个动画片段在精灵图中的排布参数
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimationSpec {
    /// 所在行索引（从 0 开始）
    pub row: u32,
    /// 起始列索引（默认 0）
    #[serde(default)]
    pub col_start: u32,
    /// 总帧数（>= 1）
    pub frames: u32,
    /// 播放帧率
    pub fps: f32,
    /// 是否水平翻转渲染
    #[serde(default)]
    pub flip_x: bool,
    /// 是否循环播放
    #[serde(default = "default_true")]
    pub looping: bool,
}

const fn default_true() -> bool {
    true
}

/// 精灵图元数据配置（支持 TOML 和 JSON 外部皮肤描述）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteSheetMeta {
    pub sheet_width: u32,
    pub sheet_height: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub animations: HashMap<String, AnimationSpec>,
}

/// 传给 GPU 渲染器的单帧 UV 裁剪矩形与翻转标记
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameUv {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub flip_x: bool,
    pub frame_index: u32,
}

impl SpriteSheetMeta {
    /// 内置占位像素猫精灵图布局：
    /// 4 列 × 15 行，每帧 64x64（总尺寸 256x960）
    /// 行 0..=7: 8 方向移动 (E, SE, S, SW, W, NW, N, NE)
    /// 行 8: idle, 行 9: rest, 行 10: click_left, 行 11: click_right,
    /// 行 12: click_middle, 行 13: scroll_up / scroll_down, 行 14: shake
    pub fn builtin_default() -> Self {
        let mut animations = HashMap::new();
        let dirs = [
            Direction8::East,
            Direction8::SouthEast,
            Direction8::South,
            Direction8::SouthWest,
            Direction8::West,
            Direction8::NorthWest,
            Direction8::North,
            Direction8::NorthEast,
        ];
        for dir in dirs {
            animations.insert(
                dir.anim_key().to_string(),
                AnimationSpec {
                    row: dir.row_index(),
                    col_start: 0,
                    frames: 4,
                    fps: 10.0,
                    flip_x: false,
                    looping: true,
                },
            );
        }
        animations.insert(
            "idle".into(),
            AnimationSpec {
                row: 8,
                col_start: 0,
                frames: 4,
                fps: 3.5,
                flip_x: false,
                looping: true,
            },
        );
        animations.insert(
            "rest".into(),
            AnimationSpec {
                row: 9,
                col_start: 0,
                frames: 4,
                fps: 2.0,
                flip_x: false,
                looping: true,
            },
        );
        animations.insert(
            "click_left".into(),
            AnimationSpec {
                row: 10,
                col_start: 0,
                frames: 4,
                fps: 16.0,
                flip_x: false,
                looping: false,
            },
        );
        animations.insert(
            "click_right".into(),
            AnimationSpec {
                row: 11,
                col_start: 0,
                frames: 4,
                fps: 14.0,
                flip_x: false,
                looping: false,
            },
        );
        animations.insert(
            "click_middle".into(),
            AnimationSpec {
                row: 12,
                col_start: 0,
                frames: 4,
                fps: 14.0,
                flip_x: false,
                looping: false,
            },
        );
        animations.insert(
            "scroll_up".into(),
            AnimationSpec {
                row: 13,
                col_start: 0,
                frames: 2,
                fps: 10.0,
                flip_x: false,
                looping: true,
            },
        );
        animations.insert(
            "scroll_down".into(),
            AnimationSpec {
                row: 13,
                col_start: 2,
                frames: 2,
                fps: 10.0,
                flip_x: false,
                looping: true,
            },
        );
        animations.insert(
            "shake".into(),
            AnimationSpec {
                row: 14,
                col_start: 0,
                frames: 4,
                fps: 18.0,
                flip_x: false,
                looping: true,
            },
        );

        Self {
            sheet_width: 256,
            sheet_height: 960,
            frame_width: 64,
            frame_height: 64,
            animations,
        }
    }

    pub fn from_toml_str(src: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(src)
    }

    pub fn from_json_str(src: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(src)
    }

    /// 外部精灵使用独立的上下滚动片段；旧图集没有 scroll_down 时仍复用 scroll_up。
    pub fn resolve_state(&self, state: &crate::RenderState) -> FrameUv {
        if state.action == CatAction::Roll
            && state.roll_direction > 0.
            && self.animations.contains_key("scroll_down")
        {
            self.frame_for_key("scroll_down", state.anim_time)
        } else {
            self.resolve_frame(state.action, state.direction, state.anim_time)
        }
    }

    /// 按动作、朝向和动画时间解析当前帧 UV 坐标
    pub fn resolve_frame(&self, action: CatAction, dir: Direction8, anim_time: f32) -> FrameUv {
        self.frame_for_key(action.anim_key(dir), anim_time)
    }

    fn frame_for_key(&self, key: &str, anim_time: f32) -> FrameUv {
        let spec = self
            .animations
            .get(key)
            .or_else(|| self.animations.get("idle"))
            .or_else(|| self.animations.values().next());

        let (row, col, flip_x, frame_index) = match spec {
            Some(spec) => {
                let count = spec.frames.max(1);
                let raw = (anim_time.max(0.0) * spec.fps.max(0.1)).floor() as u32;
                let idx = if spec.looping {
                    raw % count
                } else {
                    raw.min(count - 1)
                };
                (spec.row, spec.col_start + idx, spec.flip_x, idx)
            }
            None => (0, 0, false, 0),
        };

        let sw = self.sheet_width.max(1) as f32;
        let sh = self.sheet_height.max(1) as f32;
        let fw = self.frame_width.max(1) as f32;
        let fh = self.frame_height.max(1) as f32;

        let u0 = ((col as f32) * fw / sw).clamp(0.0, 1.0);
        let v0 = ((row as f32) * fh / sh).clamp(0.0, 1.0);
        let u1 = (((col + 1) as f32) * fw / sw).clamp(0.0, 1.0);
        let v1 = (((row + 1) as f32) * fh / sh).clamp(0.0, 1.0);

        FrameUv {
            u0,
            v0,
            u1,
            v1,
            flip_x,
            frame_index,
        }
    }
}
