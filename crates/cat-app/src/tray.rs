use cat_core::{CatCoat, DotMode, GlobalInput};
use tracing::{info, warn};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};

/// 来自系统托盘菜单的控制指令
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrayCommand {
    ToggleCat,
    SetDotMode(DotMode),
    SetCoat(CatCoat),
    SetScale(f32),
    Preview(GlobalInput),
    ReloadConfig,
    Quit,
}

fn choice_by_id<T: Copy>(choices: &[(T, CheckMenuItem)], id: &MenuId) -> Option<T> {
    choices
        .iter()
        .find(|(_, item)| item.id() == id)
        .map(|(value, _)| *value)
}

fn check_active<T: PartialEq>(choices: &[(T, CheckMenuItem)], active: T) -> bool {
    let mut matched = false;
    for (value, item) in choices {
        let checked = *value == active;
        item.set_checked(checked);
        matched |= checked;
    }
    matched
}

struct ScaleChoices(Vec<(f32, CheckMenuItem)>);

impl ScaleChoices {
    fn new() -> Self {
        let items = [35, 50, 75, 100, 125, 150, 175, 200, 250, 300]
            .into_iter()
            .map(|percent| {
                let item = CheckMenuItem::new(format!("{percent}%"), true, false, None);
                (percent as f32 / 100.0, item)
            })
            .collect();
        Self(items)
    }

    fn select(&self, active: f32) -> String {
        if check_active(&self.0, active) {
            "桌宠大小".to_owned()
        } else {
            let percent = (active * 10_000.).round() / 100.;
            format!("桌宠大小（自定义 {percent}%）")
        }
    }
}

fn coat_choices(active: CatCoat) -> Vec<(CatCoat, CheckMenuItem)> {
    CatCoat::ALL
        .into_iter()
        .map(|coat| {
            let item = CheckMenuItem::new(coat.display_name(), true, coat == active, None);
            (coat, item)
        })
        .collect()
}

pub struct TrayController {
    tray: Option<TrayIcon>,
    toggle_cat_id: MenuId,
    loading_id: MenuId,
    meow_id: MenuId,
    reload_id: MenuId,
    quit_id: MenuId,
    coat_items: Vec<(CatCoat, CheckMenuItem)>,
    dot_items: Vec<(DotMode, CheckMenuItem)>,
    scale_sub: Submenu,
    scales: ScaleChoices,
}

impl TrayController {
    pub fn try_new(initial_coat: CatCoat, initial_dot_mode: DotMode, initial_scale: f32) -> Self {
        let menu = Menu::new();
        let toggle_cat = MenuItem::new("显示 / 隐藏猫咪", true, None);
        let toggle_cat_id = toggle_cat.id().clone();

        // 1. 切换皮肤子菜单
        let skin_sub = Submenu::new("切换皮肤", true);
        let coat_items = coat_choices(initial_coat);
        for (_, item) in &coat_items {
            let _ = skin_sub.append(item);
        }

        // 2. 定位圆点模式子菜单
        let dot_sub = Submenu::new("定位圆点", true);
        let mut dot_items = Vec::new();
        for mode in [DotMode::Off, DotMode::Smart, DotMode::Always] {
            let item =
                CheckMenuItem::new(mode.display_name(), true, mode == initial_dot_mode, None);
            let _ = dot_sub.append(&item);
            dot_items.push((mode, item));
        }

        let scales = ScaleChoices::new();
        let scale_sub = Submenu::new(scales.select(initial_scale), true);
        for (_, item) in &scales.0 {
            let _ = scale_sub.append(item);
        }

        let preview = Submenu::new("预览动画", true);
        let loading = MenuItem::new("加载中", true, None);
        let meow = MenuItem::new("喵叫（无声）", true, None);
        let _ = preview.append(&loading);
        let _ = preview.append(&meow);

        let reload = MenuItem::new("重载配置与外部皮肤", true, None);
        let reload_id = reload.id().clone();
        let sep = PredefinedMenuItem::separator();
        let quit = MenuItem::new("退出 cat-cursor", true, None);
        let quit_id = quit.id().clone();

        let _ = menu.append(&toggle_cat);
        let _ = menu.append(&skin_sub);
        let _ = menu.append(&scale_sub);
        let _ = menu.append(&preview);
        let _ = menu.append(&dot_sub);
        let _ = menu.append(&reload);
        let _ = menu.append(&sep);
        let _ = menu.append(&quit);

        let icon = build_cat_tray_icon(initial_coat);
        let tray = match icon.and_then(|ic| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("cat-cursor · 桌面猫咪光标")
                .with_icon(ic)
                .build()
                .map_err(|e| format!("{e}"))
        }) {
            Ok(icon) => {
                info!(coat = initial_coat.id(), "系统托盘图标已创建");
                Some(icon)
            }
            Err(err) => {
                warn!(%err, "系统托盘创建失败（可能当前环境无托盘宿主），应用仍继续运行");
                None
            }
        };

        Self {
            tray,
            toggle_cat_id,
            loading_id: loading.id().clone(),
            meow_id: meow.id().clone(),
            reload_id,
            quit_id,
            coat_items,
            dot_items,
            scale_sub,
            scales,
        }
    }

    pub fn set_active_coat(&self, active: CatCoat) {
        check_active(&self.coat_items, active);
        if let Some(tray) = &self.tray
            && let Ok(icon) = build_cat_tray_icon(active)
        {
            let _ = tray.set_icon(Some(icon));
        }
    }

    pub fn set_active_dot_mode(&self, active: DotMode) {
        check_active(&self.dot_items, active);
    }

    pub fn set_active_scale(&self, active: f32) {
        self.scale_sub.set_text(self.scales.select(active));
    }

    /// 非阻塞拉取当前待处理的托盘菜单事件
    pub fn poll_commands(&self) -> Vec<TrayCommand> {
        let mut cmds = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.toggle_cat_id {
                cmds.push(TrayCommand::ToggleCat);
            } else if event.id == self.loading_id {
                cmds.push(TrayCommand::Preview(GlobalInput::Loading(true)));
            } else if event.id == self.meow_id {
                cmds.push(TrayCommand::Preview(GlobalInput::Meow));
            } else if event.id == self.reload_id {
                cmds.push(TrayCommand::ReloadConfig);
            } else if event.id == self.quit_id {
                cmds.push(TrayCommand::Quit);
            } else if let Some(scale) = choice_by_id(&self.scales.0, &event.id) {
                cmds.push(TrayCommand::SetScale(scale));
            } else if let Some(coat) = choice_by_id(&self.coat_items, &event.id) {
                cmds.push(TrayCommand::SetCoat(coat));
            } else if let Some(mode) = choice_by_id(&self.dot_items, &event.id) {
                cmds.push(TrayCommand::SetDotMode(mode));
            }
        }
        cmds
    }
}

/// 按当前皮肤配色生成 32x32 萌猫托盘图标（贴纸白边 + 当前猫色 + 对应瞳色）
fn build_cat_tray_icon(coat: CatCoat) -> Result<Icon, String> {
    Icon::from_rgba(tray_pixels(coat), 32, 32).map_err(|e| format!("构造托盘图标失败: {e}"))
}

fn tray_pixels(coat: CatCoat) -> Vec<u8> {
    const W: u32 = 32;
    const H: u32 = 32;
    let mut rgba = vec![0u8; (W * H * 4) as usize];

    let mut plot = |gx: i32, gy: i32, color: [u8; 4]| {
        if !(0..16).contains(&gx) || !(0..16).contains(&gy) {
            return;
        }
        for dy in 0..2 {
            for dx in 0..2 {
                let x = (gx * 2 + dx) as u32;
                let y = (gy * 2 + dy) as u32;
                let off = ((y * W + x) * 4) as usize;
                rgba[off..off + 4].copy_from_slice(&color);
            }
        }
    };

    let border = [246, 246, 243, 255];
    let (fur, ear_in, eye_l, eye_r, nose) = match coat {
        CatCoat::MaineCoon => {
            // 少爷的尖耳、银灰虎斑和颈侧白毛。左右镜像，编译时限定每半行 8 格。
            const HALF: [&[u8; 8]; 16] = [
                b"..W.....",
                b".WDW....",
                b".WBDW...",
                b".WBCDW..",
                b".WBCCWWW",
                b".WDBCBBD",
                b".WBDBDBD",
                b"WBBBKKDB",
                b".WBKEEKB",
                b"WDBBKCBK",
                b".WBCCCKN",
                b"WDBBCCCK",
                b".WWDBCCC",
                b"..WCCDBC",
                b"..WCCDCC",
                b"...WW.WW",
            ];
            for (y, row) in HALF.iter().enumerate() {
                for (x, &pixel) in row.iter().enumerate() {
                    let color = match pixel {
                        b'W' => border,
                        b'B' => [173, 176, 184, 255],
                        b'D' => [76, 77, 85, 255],
                        b'C' => [255, 255, 255, 255],
                        b'E' => [218, 206, 131, 255],
                        b'K' => [22, 23, 27, 255],
                        b'N' => [243, 153, 160, 255],
                        _ => continue,
                    };
                    plot(x as i32, y as i32, color);
                    plot(15 - x as i32, y as i32, color);
                }
            }
            return rgba;
        }
        CatCoat::Black => (
            [18, 20, 24, 255],
            [76, 54, 64, 255],
            [234, 183, 60, 255],
            [234, 183, 60, 255],
            [92, 68, 76, 255],
        ),
        CatCoat::Orange => (
            [238, 142, 53, 255],
            [244, 165, 156, 255],
            [29, 13, 4, 255],
            [29, 13, 4, 255],
            [214, 102, 86, 255],
        ),
        CatCoat::Tuxedo => (
            [24, 27, 34, 255],
            [234, 156, 174, 255],
            [154, 226, 98, 255],
            [154, 226, 98, 255],
            [236, 142, 160, 255],
        ),
        CatCoat::Calico => (
            [252, 247, 238, 255],
            [236, 139, 50, 255],
            [30, 20, 10, 255],
            [30, 20, 10, 255],
            [236, 140, 154, 255],
        ),
        CatCoat::Siamese => (
            [243, 231, 211, 255],
            [74, 52, 40, 255],
            [102, 194, 255, 255],
            [102, 194, 255, 255],
            [74, 52, 40, 255],
        ),
        CatCoat::White => (
            [250, 249, 246, 255],
            [247, 168, 184, 255],
            [98, 184, 255, 255],
            [240, 182, 58, 255],
            [245, 154, 176, 255],
        ),
    };

    for y in 4..=13 {
        for x in 2..=13 {
            let edge = x == 2 || x == 13 || y == 13 || (y == 4 && (5..=10).contains(&x));
            plot(x, y, if edge { border } else { fur });
        }
    }
    for &(ex, inner_x) in &[(3, 4), (11, 11)] {
        plot(ex, 2, border);
        plot(ex + 1, 2, border);
        plot(ex - 1, 3, border);
        plot(ex + 2, 3, border);
        plot(ex, 3, fur);
        plot(inner_x, 4, ear_in);
    }
    plot(5, 8, eye_l);
    plot(10, 8, eye_r);
    plot(7, 10, nose);
    plot(8, 10, nose);

    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maine_coon_tray_icon_has_silver_stripes_and_light_olive_eyes() {
        let rgba = tray_pixels(CatCoat::MaineCoon);
        let count = |rgb: [u8; 3]| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3] == rgb && p[3] == 255)
                .count()
        };
        assert!(count([173, 176, 184]) > 100);
        assert!(count([76, 77, 85]) > 30);
        assert!(count([218, 206, 131]) >= 8);
        assert!(count([255, 255, 255]) > 50);
    }

    #[test]
    fn selecting_each_coat_shows_one_checked_item_and_a_distinct_icon() {
        let mut icons = std::collections::HashSet::new();
        let items = coat_choices(CatCoat::Black);
        assert_eq!(items.len(), 7);
        for active in CatCoat::ALL {
            let (_, item) = items
                .iter()
                .find(|(_, item)| item.text() == active.display_name())
                .unwrap();
            let choice = choice_by_id(&items, item.id()).unwrap();
            assert_eq!(choice, active);
            check_active(&items, choice);
            let checked: Vec<_> = items.iter().filter(|(_, item)| item.is_checked()).collect();
            assert_eq!(checked.len(), 1);
            assert_eq!(checked[0].0, active);
            assert_eq!(checked[0].1.text(), active.display_name());
            assert!(build_cat_tray_icon(active).is_ok());
            assert!(
                icons.insert(tray_pixels(active)),
                "duplicate icon: {active:?}"
            );
        }
    }

    #[test]
    fn size_choices_send_the_advertised_factor_and_show_custom_values() {
        let sizes = ScaleChoices::new();
        for (label, factor) in [
            ("50%", 0.5),
            ("75%", 0.75),
            ("100%", 1.0),
            ("125%", 1.25),
            ("150%", 1.5),
            ("200%", 2.0),
        ] {
            let (_, item) = sizes.0.iter().find(|(_, i)| i.text() == label).unwrap();
            assert_eq!(choice_by_id(&sizes.0, item.id()), Some(factor));
            sizes.select(factor);
            assert!(item.is_checked());
            assert_eq!(sizes.0.iter().filter(|(_, i)| i.is_checked()).count(), 1);
        }
        assert!(sizes.select(1.375).contains("137.5%"));
        assert!(!sizes.0.iter().any(|(_, i)| i.is_checked()));
        assert!(!sizes.select(1.0).contains("137.5%"));
    }
}
