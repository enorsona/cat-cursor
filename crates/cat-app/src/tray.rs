use cat_core::i18n::{Language, Locale, current_locale};
use cat_core::{CatCoat, DotMode, GlobalInput, tr_format};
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
    SetLanguage(Language),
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

    fn select(&self, active: f32, locale: Locale) -> String {
        if check_active(&self.0, active) {
            locale.text("桌宠大小", "猫の大きさ", "Cat Size").to_owned()
        } else {
            let percent = (active * 10_000.).round() / 100.;
            match locale {
                Locale::Zh => format!("桌宠大小（自定义 {percent}%）"),
                Locale::Ja => format!("猫の大きさ（カスタム {percent}%）"),
                Locale::En => format!("Cat Size (Custom {percent}%)"),
            }
        }
    }
}

// Keep the native handles through language changes. Labels can be translated
// without detaching the menu or invalidating events queued under an old ID.
struct TrayItems {
    toggle_cat: MenuItem,
    loading: MenuItem,
    meow: MenuItem,
    reload: MenuItem,
    quit: MenuItem,
    coats: Vec<(CatCoat, CheckMenuItem)>,
    dots: Vec<(DotMode, CheckMenuItem)>,
    languages: Vec<(Language, CheckMenuItem)>,
    scales: ScaleChoices,
}

impl TrayItems {
    fn new(coat: CatCoat, dot: DotMode) -> Self {
        fn choices<T: PartialEq>(
            values: impl IntoIterator<Item = T>,
            active: T,
        ) -> Vec<(T, CheckMenuItem)> {
            values
                .into_iter()
                .map(|value| {
                    let item = CheckMenuItem::new("", true, value == active, None);
                    (value, item)
                })
                .collect()
        }
        let item = || MenuItem::new("", true, None);
        Self {
            toggle_cat: item(),
            loading: item(),
            meow: item(),
            reload: item(),
            quit: item(),
            coats: choices(CatCoat::ALL, coat),
            dots: choices([DotMode::Off, DotMode::Smart, DotMode::Always], dot),
            languages: choices(Language::ALL, Language::Auto),
            scales: ScaleChoices::new(),
        }
    }

    fn relabel(&self, language: Language, locale: Locale) {
        self.toggle_cat.set_text(locale.text(
            "显示 / 隐藏猫咪",
            "猫を表示／非表示",
            "Show / Hide Cat",
        ));
        self.loading
            .set_text(locale.text("加载中", "読み込み中", "Loading"));
        self.meow
            .set_text(locale.text("喵叫（无声）", "鳴く（音声なし）", "Meow (Silent)"));
        self.reload.set_text(locale.text(
            "重载配置与外部皮肤",
            "設定と外部スキンを再読み込み",
            "Reload Settings and External Skin",
        ));
        self.quit
            .set_text(locale.text("退出 cat-cursor", "cat-cursor を終了", "Quit cat-cursor"));

        for (coat, item) in &self.coats {
            item.set_text(coat.localized_name(locale));
        }
        for (mode, item) in &self.dots {
            item.set_text(mode.localized_name(locale));
        }
        for (choice, item) in &self.languages {
            item.set_text(choice.label(locale));
        }
        check_active(&self.languages, language);
    }

    fn command(&self, id: &MenuId) -> Option<TrayCommand> {
        if id == self.toggle_cat.id() {
            Some(TrayCommand::ToggleCat)
        } else if id == self.loading.id() {
            Some(TrayCommand::Preview(GlobalInput::Loading(true)))
        } else if id == self.meow.id() {
            Some(TrayCommand::Preview(GlobalInput::Meow))
        } else if id == self.reload.id() {
            Some(TrayCommand::ReloadConfig)
        } else if id == self.quit.id() {
            Some(TrayCommand::Quit)
        } else {
            choice_by_id(&self.scales.0, id)
                .map(TrayCommand::SetScale)
                .or_else(|| choice_by_id(&self.coats, id).map(TrayCommand::SetCoat))
                .or_else(|| choice_by_id(&self.dots, id).map(TrayCommand::SetDotMode))
                .or_else(|| choice_by_id(&self.languages, id).map(TrayCommand::SetLanguage))
        }
    }
}

pub struct TrayController {
    tray: Option<TrayIcon>,
    items: TrayItems,
    skin_sub: Submenu,
    scale_sub: Submenu,
    preview: Submenu,
    dot_sub: Submenu,
    language_sub: Submenu,
}

fn tooltip(locale: Locale) -> &'static str {
    locale.text(
        "cat-cursor · 桌面猫咪光标",
        "cat-cursor · デスクトップの猫カーソル",
        "cat-cursor · Desktop Cat Cursor",
    )
}

impl TrayController {
    pub fn try_new(
        initial_coat: CatCoat,
        initial_dot_mode: DotMode,
        initial_scale: f32,
        language: Language,
    ) -> Self {
        let mut controller = Self {
            tray: None,
            items: TrayItems::new(initial_coat, initial_dot_mode),
            skin_sub: Submenu::new("", true),
            scale_sub: Submenu::new("", true),
            preview: Submenu::new("", true),
            dot_sub: Submenu::new("", true),
            language_sub: Submenu::new("", true),
        };
        controller.set_active_language(language, initial_scale);
        let menu = controller.build_menu();
        let locale = current_locale();
        controller.tray = match build_cat_tray_icon(initial_coat).and_then(|icon| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip(tooltip(locale))
                .with_icon(icon)
                .build()
                .map_err(|e| e.to_string())
        }) {
            Ok(icon) => {
                info!(
                    coat = initial_coat.id(),
                    "{}",
                    locale.text(
                        "系统托盘图标已创建",
                        "トレイアイコンを作成しました",
                        "Created tray icon"
                    )
                );
                Some(icon)
            }
            Err(err) => {
                warn!(%err, "{}", locale.text(
                    "系统托盘创建失败，应用将继续运行",
                    "トレイアイコンを作成できませんでした。アプリはそのまま動作します",
                    "Could not create the tray icon. The app will keep running.",
                ));
                None
            }
        };
        controller
    }

    fn build_menu(&self) -> Menu {
        let menu = Menu::new();
        let _ = menu.append(&self.items.toggle_cat);
        for (_, item) in &self.items.coats {
            let _ = self.skin_sub.append(item);
        }
        for (_, item) in &self.items.scales.0 {
            let _ = self.scale_sub.append(item);
        }
        let _ = self.preview.append(&self.items.loading);
        let _ = self.preview.append(&self.items.meow);
        for (_, item) in &self.items.dots {
            let _ = self.dot_sub.append(item);
        }
        for (_, item) in &self.items.languages {
            let _ = self.language_sub.append(item);
        }
        let _ = menu.append_items(&[
            &self.skin_sub,
            &self.scale_sub,
            &self.preview,
            &self.dot_sub,
            &self.language_sub,
            &self.items.reload,
            &PredefinedMenuItem::separator(),
            &self.items.quit,
        ]);
        menu
    }

    pub fn set_active_language(&self, language: Language, scale: f32) {
        let locale = current_locale();
        self.items.relabel(language, locale);
        self.skin_sub
            .set_text(locale.text("切换皮肤", "猫の種類", "Change Skin"));
        self.preview.set_text(locale.text(
            "预览动画",
            "アニメーションのプレビュー",
            "Preview Animation",
        ));
        self.dot_sub
            .set_text(locale.text("定位圆点", "カーソルの目印", "Pointer Dot"));
        self.language_sub
            .set_text(locale.text("语言 / Language", "言語 / Language", "Language"));
        self.set_active_scale(scale);
        if let Some(tray) = &self.tray {
            let _ = tray.set_tooltip(Some(tooltip(locale)));
        }
    }

    pub fn set_active_coat(&self, active: CatCoat) {
        check_active(&self.items.coats, active);
        if let Some(tray) = &self.tray
            && let Ok(icon) = build_cat_tray_icon(active)
        {
            let _ = tray.set_icon(Some(icon));
        }
    }

    pub fn set_active_dot_mode(&self, active: DotMode) {
        check_active(&self.items.dots, active);
    }

    pub fn set_active_scale(&self, active: f32) {
        self.scale_sub
            .set_text(self.items.scales.select(active, current_locale()));
    }

    /// 非阻塞拉取当前待处理的托盘菜单事件
    pub fn poll_commands(&self) -> Vec<TrayCommand> {
        MenuEvent::receiver()
            .try_iter()
            .filter_map(|event| self.items.command(&event.id))
            .collect()
    }
}

/// 按当前皮肤配色生成 32x32 萌猫托盘图标（贴纸白边 + 当前猫色 + 对应瞳色）
fn build_cat_tray_icon(coat: CatCoat) -> Result<Icon, String> {
    Icon::from_rgba(tray_pixels(coat), 32, 32).map_err(|e| {
        tr_format!(
            "构造托盘图标失败：{e}",
            "トレイアイコンを作成できませんでした（{e}）",
            "Could not create tray icon ({e})",
        )
    })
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
    fn changing_language_localizes_custom_size_and_preserves_precision() {
        let sizes = ScaleChoices::new();
        assert_eq!(
            sizes.select(1.375, Locale::Ja),
            "猫の大きさ（カスタム 137.5%）"
        );
        assert_eq!(sizes.select(1.375, Locale::En), "Cat Size (Custom 137.5%)");
        assert_eq!(sizes.select(1.375, Locale::Zh), "桌宠大小（自定义 137.5%）");
    }

    #[test]
    fn relabeling_keeps_commands_and_checked_values() {
        let items = TrayItems::new(CatCoat::MaineCoon, DotMode::Smart);
        items.scales.select(1.25, Locale::Zh);
        let mut commands = vec![
            (items.toggle_cat.id().clone(), TrayCommand::ToggleCat),
            (
                items.loading.id().clone(),
                TrayCommand::Preview(GlobalInput::Loading(true)),
            ),
            (
                items.meow.id().clone(),
                TrayCommand::Preview(GlobalInput::Meow),
            ),
            (items.reload.id().clone(), TrayCommand::ReloadConfig),
            (items.quit.id().clone(), TrayCommand::Quit),
        ];
        for (coat, item) in &items.coats {
            commands.push((item.id().clone(), TrayCommand::SetCoat(*coat)));
        }
        for (mode, item) in &items.dots {
            commands.push((item.id().clone(), TrayCommand::SetDotMode(*mode)));
        }
        for (language, item) in &items.languages {
            commands.push((item.id().clone(), TrayCommand::SetLanguage(*language)));
        }
        for (value, item) in &items.scales.0 {
            commands.push((item.id().clone(), TrayCommand::SetScale(*value)));
        }
        for (choice, locale, system, quit) in [
            (Language::Zh, Locale::Zh, "跟随系统", "退出 cat-cursor"),
            (
                Language::En,
                Locale::En,
                "Use System Language",
                "Quit cat-cursor",
            ),
            (
                Language::Ja,
                Locale::Ja,
                "システム設定に従う",
                "cat-cursor を終了",
            ),
            (
                Language::Auto,
                Locale::En,
                "Use System Language",
                "Quit cat-cursor",
            ),
        ] {
            items.relabel(choice, locale);
            assert_eq!(items.quit.text(), quit);
            let languages: Vec<_> = items
                .languages
                .iter()
                .map(|(_, item)| item.text())
                .collect();
            assert_eq!(languages, [system, "简体中文", "日本語", "English"]);
            for (language, item) in &items.languages {
                assert_eq!(item.is_checked(), *language == choice);
            }
            for (coat, item) in &items.coats {
                assert_eq!(item.text(), coat.localized_name(locale));
                assert_eq!(item.is_checked(), *coat == CatCoat::MaineCoon);
            }
            for (mode, item) in &items.dots {
                assert_eq!(item.text(), mode.localized_name(locale));
                assert_eq!(item.is_checked(), *mode == DotMode::Smart);
            }
            for (scale, item) in &items.scales.0 {
                assert_eq!(item.is_checked(), *scale == 1.25);
            }
            for (id, command) in &commands {
                assert_eq!(items.command(id), Some(*command));
            }
        }
    }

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
        let menu = TrayItems::new(CatCoat::Black, DotMode::Off);
        menu.relabel(Language::Zh, Locale::Zh);
        let items = menu.coats;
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
            sizes.select(factor, Locale::Zh);
            assert!(item.is_checked());
            assert_eq!(sizes.0.iter().filter(|(_, i)| i.is_checked()).count(), 1);
        }
        assert!(sizes.select(1.375, Locale::Zh).contains("137.5%"));
        assert!(!sizes.0.iter().any(|(_, i)| i.is_checked()));
        assert!(!sizes.select(1.0, Locale::Zh).contains("137.5%"));
    }
}
