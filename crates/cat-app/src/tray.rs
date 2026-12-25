use cat_core::{CatCoat, DotMode};
use tracing::{info, warn};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};

/// 来自系统托盘菜单的控制指令
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    ToggleCat,
    SetDotMode(DotMode),
    SetCoat(CatCoat),
    ReloadConfig,
    Quit,
}

pub struct TrayController {
    tray: Option<TrayIcon>,
    toggle_cat_id: MenuId,
    reload_id: MenuId,
    quit_id: MenuId,
    coat_items: Vec<(CatCoat, CheckMenuItem, MenuId)>,
    dot_items: Vec<(DotMode, CheckMenuItem, MenuId)>,
}

impl TrayController {
    /// 初始化系统托盘图标与子菜单（支持 6 套皮肤实时切换 + 3 档定位球模式）
    pub fn try_new(initial_coat: CatCoat, initial_dot_mode: DotMode) -> Self {
        let menu = Menu::new();
        let toggle_cat = MenuItem::new("显示 / 隐藏猫咪", true, None);
        let toggle_cat_id = toggle_cat.id().clone();

        // 1. 切换皮肤子菜单
        let skin_sub = Submenu::new("切换皮肤", true);
        let mut coat_items = Vec::new();
        for coat in CatCoat::ALL {
            let item = CheckMenuItem::new(coat.display_name(), true, coat == initial_coat, None);
            let id = item.id().clone();
            let _ = skin_sub.append(&item);
            coat_items.push((coat, item, id));
        }

        // 2. 定位圆点模式子菜单
        let dot_sub = Submenu::new("定位圆点", true);
        let mut dot_items = Vec::new();
        for mode in [DotMode::Off, DotMode::Smart, DotMode::Always] {
            let item =
                CheckMenuItem::new(mode.display_name(), true, mode == initial_dot_mode, None);
            let id = item.id().clone();
            let _ = dot_sub.append(&item);
            dot_items.push((mode, item, id));
        }

        let reload = MenuItem::new("重载配置与外部皮肤", true, None);
        let reload_id = reload.id().clone();
        let sep = PredefinedMenuItem::separator();
        let quit = MenuItem::new("退出 cat-cursor", true, None);
        let quit_id = quit.id().clone();

        let _ = menu.append(&toggle_cat);
        let _ = menu.append(&skin_sub);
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
            reload_id,
            quit_id,
            coat_items,
            dot_items,
        }
    }

    pub fn set_active_coat(&self, active: CatCoat) {
        for (coat, item, _) in &self.coat_items {
            item.set_checked(*coat == active);
        }
        if let Some(tray) = &self.tray
            && let Ok(icon) = build_cat_tray_icon(active)
        {
            let _ = tray.set_icon(Some(icon));
        }
    }

    pub fn set_active_dot_mode(&self, active: DotMode) {
        for (mode, item, _) in &self.dot_items {
            item.set_checked(*mode == active);
        }
    }

    /// 非阻塞拉取当前待处理的托盘菜单事件
    pub fn poll_commands(&self) -> Vec<TrayCommand> {
        let mut cmds = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.toggle_cat_id {
                cmds.push(TrayCommand::ToggleCat);
            } else if event.id == self.reload_id {
                cmds.push(TrayCommand::ReloadConfig);
            } else if event.id == self.quit_id {
                cmds.push(TrayCommand::Quit);
            } else if let Some((coat, _, _)) =
                self.coat_items.iter().find(|(_, _, id)| *id == event.id)
            {
                cmds.push(TrayCommand::SetCoat(*coat));
            } else if let Some((mode, _, _)) =
                self.dot_items.iter().find(|(_, _, id)| *id == event.id)
            {
                cmds.push(TrayCommand::SetDotMode(*mode));
            }
        }
        cmds
    }
}

/// 按当前皮肤配色生成 32x32 萌猫托盘图标（贴纸白边 + 当前猫色 + 对应瞳色）
fn build_cat_tray_icon(coat: CatCoat) -> Result<Icon, String> {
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

    Icon::from_rgba(rgba, W, H).map_err(|e| format!("构造托盘图标失败: {e}"))
}
