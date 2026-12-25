use std::cell::Cell;

use cat_core::{GlobalInput, MouseButton};

/// 只改变动画收到的按键，系统仍接收原始鼠标事件。
#[derive(Default)]
pub(super) struct Buttons {
    ctrl_left: Cell<bool>,
}

impl Buttons {
    pub fn event(&self, physical: MouseButton, pressed: bool, ctrl: bool) -> GlobalInput {
        // 按下时确定动作，不能根据抬起时的 Ctrl 状态重新判定。
        let logical = if physical == MouseButton::Left {
            if pressed {
                self.ctrl_left.set(ctrl);
            }
            if self.ctrl_left.get() {
                MouseButton::Right
            } else {
                MouseButton::Left
            }
        } else {
            physical
        };
        if pressed {
            GlobalInput::MouseDown(logical)
        } else {
            GlobalInput::MouseUp(logical)
        }
    }
}

/// 无精确像素增量的滚轮按每格三行、每行 16 个逻辑像素换算。
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(super) const NOTCH: f32 = 48.0;

pub(super) fn wheel(delta_x: f32, delta_y: f32, ctrl: bool) -> Option<GlobalInput> {
    (!ctrl && delta_x.abs().max(delta_y.abs()) > 0.01)
        .then_some(GlobalInput::Scroll { delta_x, delta_y })
}

#[cfg(test)]
mod tests {
    use super::*;
    use GlobalInput::{MouseDown, MouseUp, Scroll};
    use MouseButton::{Left, Middle, Right};

    #[test]
    fn ctrl_click_tracks_the_original_press_even_if_ctrl_changes() {
        let buttons = Buttons::default();
        assert_eq!(buttons.event(Left, true, true), MouseDown(Right));
        assert_eq!(buttons.event(Left, false, false), MouseUp(Right));
        assert_eq!(buttons.event(Left, true, false), MouseDown(Left));
        assert_eq!(buttons.event(Left, false, true), MouseUp(Left));
        for button in [Middle, Right] {
            assert_eq!(buttons.event(button, true, true), MouseDown(button));
            assert_eq!(buttons.event(button, false, false), MouseUp(button));
        }
    }

    #[test]
    fn wheel_keeps_both_axes_but_ignores_zoom_and_empty_events() {
        assert_eq!(
            wheel(8.0, -2.0, false),
            Some(Scroll {
                delta_x: 8.0,
                delta_y: -2.0
            })
        );
        assert_eq!(wheel(8.0, 0.0, true), None);
        assert_eq!(wheel(0.0, 0.0, false), None);
    }
}
