use serde::{Deserialize, Serialize};

/// 跨平台鼠标按键枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// 由各平台壳层采集并统一转换的全局输入事件
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GlobalInput {
    /// 系统真实光标逻辑坐标（左上角为原点）
    PointerMove { x: f32, y: f32 },
    /// 鼠标按键按下
    MouseDown(MouseButton),
    /// 鼠标按键抬起
    MouseUp(MouseButton),
    /// 鼠标滚轮滚动（delta_y > 0 表示向上滚，< 0 表示向下滚）
    Scroll { delta_x: f32, delta_y: f32 },
}
