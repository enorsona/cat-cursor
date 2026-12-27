use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::skins::{self, Skin};
use cat_core::i18n::{Language, set_locale};
use cat_core::{
    CatAction, CatCoat, CatWorld, DotMode, FollowTuning, MovementMode, PhysicsParams, RenderState,
    tr,
};
use cat_render::{DotStyle, SkinAtlas, SkinSource};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub display: DisplayConfig,
    #[serde(default)]
    pub dot: DotConfig,
    #[serde(default)]
    pub cat: CatSectionConfig,
    #[serde(default)]
    pub skin: SkinConfig,
    #[serde(default)]
    pub skin_scales: std::collections::BTreeMap<String, f32>,
    #[serde(skip)]
    pub current: Option<Skin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayConfig {
    #[serde(default)]
    pub language: Language,
    #[serde(default = "default_true")]
    pub show_cat: bool,
    /// 兼容旧版配置字段；优先使用 [dot].mode
    #[serde(default)]
    pub show_dot: Option<bool>,
    #[serde(default = "default_fps")]
    pub fps_limit: u32,
    /// 按动作状态自动降帧：移动/动作使用 fps_limit，待机使用 idle_fps，睡眠使用 sleep_fps
    #[serde(default = "default_true")]
    pub dynamic_fps: bool,
    #[serde(default = "default_idle_fps")]
    pub idle_fps: u32,
    #[serde(default = "default_sleep_fps")]
    pub sleep_fps: u32,
}

impl DisplayConfig {
    /// 根据当前渲染状态选择帧率上限。`pointer_active` 表示指针最近仍在移动。
    pub fn target_fps(&self, state: &RenderState, pointer_active: bool) -> u32 {
        let max = self.fps_limit.clamp(15, 240);
        if !self.dynamic_fps {
            return max;
        }
        let idle = self.idle_fps.clamp(10, max);
        let sleep = self.sleep_fps.clamp(10, max).min(idle);
        if !state.has_cursor || (!state.show_cat && !state.show_dot) {
            return sleep;
        }
        if !state.show_cat {
            return if pointer_active { max } else { idle };
        }
        let busy = pointer_active
            || state.movement_mode != MovementMode::Idle
            || state.cat_vel.0.hypot(state.cat_vel.1) > 1.0
            || state.retreat_progress.is_some()
            || state.ripples.iter().any(Option::is_some)
            || !matches!(
                state.action,
                CatAction::Idle | CatAction::Sit | CatAction::Sleep
            );
        if busy {
            max
        } else if state.action == CatAction::Sleep {
            sleep
        } else {
            idle
        }
    }
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            show_cat: true,
            show_dot: None,
            fps_limit: 60,
            dynamic_fps: true,
            idle_fps: 30,
            sleep_fps: 15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DotConfig {
    #[serde(default)]
    pub mode: DotMode,
    #[serde(default = "default_dot_radius")]
    pub radius: f32,
    #[serde(default = "default_dot_stroke")]
    pub stroke_width: f32,
    #[serde(default = "default_dot_fill")]
    pub fill_rgba: [f32; 4],
    #[serde(default = "default_dot_stroke_rgba")]
    pub stroke_rgba: [f32; 4],
}

impl Default for DotConfig {
    fn default() -> Self {
        Self {
            mode: DotMode::Off,
            radius: default_dot_radius(),
            stroke_width: default_dot_stroke(),
            fill_rgba: default_dot_fill(),
            stroke_rgba: default_dot_stroke_rgba(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CatSectionConfig {
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub sit_after_secs: f32,
    pub idle_sleep_secs: f32,
    pub follow: FollowConfig,
}

impl Default for CatSectionConfig {
    fn default() -> Self {
        let params = PhysicsParams::default();
        Self {
            offset_x: params.anchor_offset.0,
            offset_y: params.anchor_offset.1,
            scale: params.cat_scale,
            spring_stiffness: params.spring_stiffness,
            spring_damping: params.spring_damping,
            sit_after_secs: params.sit_after_secs,
            idle_sleep_secs: params.idle_sleep_secs,
            follow: FollowConfig::default(),
        }
    }
}

/// 跟随手感配置。默认值保持原有自然跟随；调高 `speed` 并关闭
/// `fatigue`/`keep_distance`/`give_way_scale` 即可回到旧版紧随鼠标的手感，
/// 关闭 `give_way_scale` 同时恢复静止后转向面对镜头。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FollowConfig {
    /// 覆盖最大跟随速度（逻辑像素/秒）；0 = 使用皮肤默认值
    pub speed: f32,
    /// 是否沿光标轨迹追随；false = 直接追向当前光标位置
    pub track_path: bool,
    /// 疲劳强度 0..1；0 = 不会疲劳
    pub fatigue: f32,
    /// 与光标保持的距离（逻辑像素）；0 = 紧贴
    pub keep_distance: f32,
    /// 让开距离倍率：相对默认退避距离的倍数（1.0 = 默认，0 = 不让开并恢复静止后转向面对镜头，上限 3.0）
    pub give_way_scale: f32,
}

impl Default for FollowConfig {
    fn default() -> Self {
        let base = FollowTuning::default();
        Self {
            speed: 0.0,
            track_path: base.track_path,
            fatigue: base.fatigue,
            keep_distance: base.keep_distance,
            give_way_scale: base.give_way_scale,
        }
    }
}

impl FollowConfig {
    /// 解析出核心跟随参数以及可选的最大速度覆盖。
    pub fn resolve(&self) -> (FollowTuning, Option<f32>) {
        let give_way_scale = if self.give_way_scale.is_finite() {
            self.give_way_scale.clamp(0.0, 3.0)
        } else {
            1.0
        };
        let tuning = FollowTuning {
            track_path: self.track_path,
            fatigue: if self.fatigue.is_finite() {
                self.fatigue.clamp(0.0, 1.0)
            } else {
                1.0
            },
            keep_distance: if self.keep_distance.is_finite() {
                self.keep_distance.clamp(0.0, 400.0)
            } else {
                32.0
            },
            give_way_scale,
        };
        let speed = if self.speed.is_finite() && self.speed > 0.0 {
            Some(self.speed.clamp(1.0, 9000.0))
        } else {
            None
        };
        (tuning, speed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinConfig {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub manifest: String,
    #[serde(default = "default_preset")]
    pub preset: String,
    #[serde(default)]
    pub sprite_png: String,
    #[serde(default)]
    pub sprite_meta: String,
}

impl Default for SkinConfig {
    fn default() -> Self {
        Self {
            active: String::new(),
            manifest: String::new(),
            preset: default_preset(),
            sprite_png: String::new(),
            sprite_meta: String::new(),
        }
    }
}

const fn default_true() -> bool {
    true
}
const fn default_fps() -> u32 {
    60
}
const fn default_idle_fps() -> u32 {
    30
}
const fn default_sleep_fps() -> u32 {
    15
}
const fn default_dot_radius() -> f32 {
    4.0
}
const fn default_dot_stroke() -> f32 {
    1.0
}
const fn default_dot_fill() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
const fn default_dot_stroke_rgba() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}
fn default_preset() -> String {
    CatCoat::default().id().to_owned()
}

fn normalized_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.35, 3.0)
    } else {
        PhysicsParams::default().cat_scale
    }
}

impl AppConfig {
    pub fn user_config_path() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        let dir = PathBuf::from(std::env::var_os("APPDATA")?);
        #[cfg(not(target_os = "windows"))]
        let dir = PathBuf::from(std::env::var_os("HOME")?).join(".config");
        dir.is_absolute()
            .then(|| dir.join("cat-cursor/config.toml"))
    }

    pub fn resolve_default_path() -> Option<PathBuf> {
        let local = PathBuf::from("config.toml");
        if local.is_file() {
            return Some(local);
        }
        Self::user_config_path().filter(|p| p.is_file())
    }

    pub fn load(explicit_path: Option<&Path>) -> (Self, Option<PathBuf>) {
        let path = explicit_path
            .map(Path::to_path_buf)
            .or_else(Self::resolve_default_path);
        let Some(cfg_path) = path else {
            let locale = Language::Auto.resolve();
            set_locale(locale);
            info!(
                "{}",
                cat_core::tr_format!(
                    "未发现 config.toml，使用默认皮肤{}，定位圆点关闭",
                    "config.toml が見つからないため、初期スキンの{}を使用し、カーソルの目印をオフにします",
                    "No config.toml found. Using {} with the pointer dot off.",
                    CatCoat::default().localized_name(locale)
                )
            );
            return (Self::default(), None);
        };
        match std::fs::read_to_string(&cfg_path) {
            Ok(content) => match toml::from_str::<Self>(&content) {
                Ok(mut parsed) => {
                    set_locale(parsed.display.language.resolve());
                    parsed.cat.scale = normalized_scale(parsed.cat.scale);
                    if let Err(err) = parsed.resolve_skin(cfg_path.parent()) {
                        warn!(%err, "Could not load CC skin, using preset");
                    }
                    info!(path = %cfg_path.display(), "{}", tr!(
                        "已加载配置文件",
                        "設定ファイルを読み込みました",
                        "Loaded configuration file."
                    ));
                    (parsed, Some(cfg_path))
                }
                Err(err) => {
                    set_locale(Language::Auto.resolve());
                    warn!(path = %cfg_path.display(), %err, "{}", tr!(
                        "配置文件解析失败，回退至默认配置",
                        "設定ファイルを解析できないため、初期設定を使用します",
                        "Could not parse the configuration file. Using defaults."
                    ));
                    (Self::default(), Some(cfg_path))
                }
            },
            Err(err) => {
                set_locale(Language::Auto.resolve());
                warn!(path = %cfg_path.display(), %err, "{}", tr!(
                    "无法读取配置文件，回退至默认配置",
                    "設定ファイルを読み込めないため、初期設定を使用します",
                    "Could not read the configuration file. Using defaults."
                ));
                (Self::default(), Some(cfg_path))
            }
        }
    }

    fn resolve_skin(&mut self, base: Option<&Path>) -> skins::Result<()> {
        let key = self.skin.active.as_str();
        let skin = if let Some(id) = key.strip_prefix("builtin:") {
            self.skin.preset = id.into();
            self.skin.sprite_png.clear();
            return Ok(());
        } else if !key.is_empty() {
            self.skin.sprite_png.clear();
            skins::list(&skins::home()?)
                .remove(key)
                .ok_or_else(|| format!("Skin not installed: {key}"))?
        } else if !self.skin.manifest.is_empty() {
            let path = resolve_relative(&self.skin.manifest, base);
            if path.file_name().is_none_or(|n| n != "skin.json") {
                return Err("Expected skin.json".into());
            }
            Skin::read(path.parent().ok_or("No skin directory")?)?
        } else {
            return Ok(());
        };
        let m = &skin.meta;
        [self.cat.offset_x, self.cat.offset_y] = m.anchor;
        self.cat.scale = normalized_scale(self.skin_scales.get(&m.id).copied().unwrap_or(m.scale));
        self.dot = m.dot.clone();
        self.display.show_dot = None;
        self.current = Some(skin);
        Ok(())
    }

    pub fn select(path: &mut Option<PathBuf>, id: &str) -> skins::Result<()> {
        let target = path
            .clone()
            .or_else(Self::resolve_default_path)
            .or_else(Self::user_config_path)
            .ok_or("No settings directory")?;
        save_setting(&target, "skin", "active", &toml_edit::value(id).to_string())?;
        *path = Some(target);
        Ok(())
    }

    /// 先在本次会话应用大小，保存失败时不影响当前动画。
    pub fn set_scale(&mut self, scale: f32, path: &mut Option<PathBuf>) -> f32 {
        self.cat.scale = normalized_scale(scale);
        // 先按 f32 的有效精度格式化，避免直接扩展为 f64 写出精度噪声。
        let (section, key) = self
            .current
            .as_ref()
            .map_or(("cat", "scale"), |s| ("skin_scales", s.meta.id.as_str()));
        Self::persist(path, section, key, &format!("{:?}", self.cat.scale));
        self.cat.scale
    }

    pub fn set_language(&mut self, language: Language, path: &mut Option<PathBuf>) {
        self.display.language = language;
        set_locale(language.resolve());
        let value = toml_edit::value(language.code()).to_string();
        Self::persist(path, "display", "language", &value);
    }

    fn persist(path: &mut Option<PathBuf>, section: &str, key: &str, literal: &str) {
        let target = path
            .clone()
            .or_else(Self::resolve_default_path)
            .or_else(Self::user_config_path);
        if let Some(target) = target {
            match save_setting(&target, section, key, literal) {
                Ok(()) => *path = Some(target),
                Err(err) => warn!(path = %target.display(), section, key, %err, "{}", tr!(
                    "设置已生效，但未能写入配置文件",
                    "変更を適用しましたが、設定ファイルに保存できませんでした",
                    "Applied the change but could not save it to the configuration file."
                )),
            }
        } else {
            warn!(
                section,
                key,
                "{}",
                tr!(
                    "无法确定用户配置目录，设置仅在本次运行生效",
                    "ユーザー設定の保存先が不明なため、変更は今回のみ有効です",
                    "Could not locate the user configuration directory. This change applies only to the current session."
                )
            );
        }
    }

    pub fn resolved_dot_mode(&self) -> DotMode {
        if self.dot.mode != DotMode::Off {
            return self.dot.mode;
        }
        if self.display.show_dot == Some(true) {
            return DotMode::Always;
        }
        DotMode::Off
    }

    pub fn resolved_coat(&self) -> CatCoat {
        CatCoat::from_name(&self.skin.preset)
    }

    pub fn to_physics_params(&self) -> PhysicsParams {
        PhysicsParams {
            anchor_offset: (self.cat.offset_x, self.cat.offset_y),
            cat_scale: normalized_scale(self.cat.scale),
            spring_stiffness: self.cat.spring_stiffness.clamp(20.0, 800.0),
            spring_damping: self.cat.spring_damping.clamp(4.0, 120.0),
            sit_after_secs: self.cat.sit_after_secs.max(0.4),
            idle_sleep_secs: self.cat.idle_sleep_secs.max(1.0),
            ..PhysicsParams::default()
        }
    }

    /// 在加载/切换皮肤之后应用跟随配置（可能覆盖皮肤的最大速度）。
    pub fn apply_follow(&self, world: &mut CatWorld) {
        let (tuning, speed) = self.cat.follow.resolve();
        if let Some(run) = speed {
            let mut movement = world.movement();
            movement.run = run.clamp(movement.brisk, 9000.0);
            world.set_movement(movement);
        }
        world.set_follow(tuning);
    }

    pub fn to_dot_style(&self) -> DotStyle {
        DotStyle {
            radius: self.dot.radius.clamp(1.0, 32.0),
            stroke_width: self.dot.stroke_width.clamp(0.0, 8.0),
            fill_rgba: self.dot.fill_rgba,
            stroke_rgba: self.dot.stroke_rgba,
        }
    }

    pub fn load_skin(&self, world: &mut CatWorld, config_path: Option<&Path>) -> SkinSource {
        if let Some(skin) = &self.current {
            match skin.design() {
                Ok(source) => {
                    info!(skin=%skin.meta.id,version=%skin.meta.version,mode=?skin.meta.mode, movement=?skin.meta.movement, "CC skin");
                    let source = activate_skin(world, self.resolved_coat(), source);
                    world.set_movement(skin.meta.movement);
                    return source;
                }
                Err(err) => warn!(%err,"Could not load skin design"),
            }
        }
        let skin = self.read_skin(config_path.and_then(Path::parent));
        activate_skin(world, self.resolved_coat(), skin)
    }

    fn read_skin(&self, base_dir: Option<&Path>) -> SkinSource {
        let png = self.skin.sprite_png.trim();
        if png.is_empty() {
            return SkinSource::ProceduralVector;
        }
        let png_path = resolve_relative(png, base_dir);
        let meta = self.skin.sprite_meta.trim();
        let meta_path = if meta.is_empty() {
            None
        } else {
            Some(resolve_relative(meta, base_dir))
        };
        match SkinAtlas::load_from_files(&png_path, meta_path.as_deref()) {
            Ok(atlas) => {
                info!(path = %png_path.display(), "{}", tr!(
                    "已加载自定义角色精灵图",
                    "カスタムキャラクターのスプライトを読み込みました",
                    "Loaded the custom character sprite."
                ));
                SkinSource::ExternalSprite(Box::new(atlas))
            }
            Err(err) => {
                warn!(%err, "{}", tr!(
                    "外部精灵图加载失败，回退至内置实时 3D 骨骼矢量皮肤",
                    "カスタムスプライトを読み込めないため、内蔵の 3D ベクタースキンを使用します",
                    "Could not load the custom sprite. Using the built-in 3D vector skin."
                ));
                SkinSource::ProceduralVector
            }
        }
    }
}

/// 从渲染器即将使用的同一份图集中安装行为。切换内置皮肤和加载失败也要清空旧规则。
pub fn activate_skin(world: &mut CatWorld, coat: CatCoat, skin: SkinSource) -> SkinSource {
    world.coat = coat;
    world.set_movement(Default::default());
    world.set_behavior(match &skin {
        SkinSource::ProceduralVector => None,
        SkinSource::ExternalSprite(atlas) => atlas.meta.behavior.clone(),
        SkinSource::Cel(model) => model.behavior.clone(),
    });
    skin
}

/// 重新读取最新配置，只替换已有值的字节范围，缺少字段时用 TOML 编辑器补齐。
fn save_setting(path: &Path, section: &str, key: &str, literal: &str) -> io::Result<()> {
    let path = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path.to_owned()
    };
    let (raw, permissions) = match path.metadata() {
        Ok(meta) if meta.is_file() && !meta.permissions().readonly() => {
            (fs::read_to_string(&path)?, Some(meta.permissions()))
        }
        Ok(_) => {
            return Err(io::Error::other(tr!(
                "配置路径不是可写的普通文件",
                "指定したパスは書き込み可能な通常ファイルではありません",
                "The configuration path is not a writable regular file."
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (String::new(), None),
        Err(e) => return Err(e),
    };
    toml::from_str::<AppConfig>(&raw).map_err(io::Error::other)?;
    let doc = toml_edit::ImDocument::parse(raw.as_str()).map_err(io::Error::other)?;
    let updated = if let Some(span) = doc
        .get(section)
        .and_then(|table| table.get(key))
        .and_then(|s| s.span())
    {
        let mut result = raw.clone();
        result.replace_range(span, literal);
        result
    } else {
        let mut doc = doc.into_mut();
        doc[section][key] = toml_edit::Item::Value(literal.parse().map_err(io::Error::other)?);
        doc.to_string()
    };
    if updated == raw {
        return Ok(());
    }

    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(updated.as_bytes())?;
    temp.as_file().sync_all()?;
    if let Some(permissions) = permissions {
        temp.as_file().set_permissions(permissions)?;
        if fs::read_to_string(&path)? != raw {
            return Err(io::Error::other(tr!(
                "保存期间配置已被修改",
                "保存中に設定ファイルが変更されました",
                "The configuration file changed while saving."
            )));
        }
        temp.persist(&path)?;
    } else {
        temp.persist_noclobber(&path)?;
    }
    Ok(())
}

fn resolve_relative(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else if let Some(dir) = base_dir {
        dir.join(p)
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 2×1 RGBA PNG, with one red and one blue pixel.
    const SHEET: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 14, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0,
        66, 255, 1, 15, 249, 3, 253, 133, 17, 153, 118, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
        130,
    ];
    const IDLE: &str = r#"
        sheet_width = 2
        sheet_height = 1
        frame_width = 1
        frame_height = 1
        [animations.idle]
        row = 0
        frames = 1
        fps = 1
    "#;

    #[test]
    fn character_example_galleon_uses_real_frames_for_retreat_and_double_click() {
        use cat_core::{GlobalInput, MouseButton};

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/galleon/config.toml");
        let (config, path) = AppConfig::load(Some(&path));
        let mut world = CatWorld::new(config.to_physics_params());
        let SkinSource::ExternalSprite(atlas) = config.load_skin(&mut world, path.as_deref())
        else {
            panic!("Galleon failed to load");
        };
        let meta = &atlas.meta;
        let wait_for = |world: &mut CatWorld, clip: &str| {
            let spec = &meta.animations[clip];
            for _ in 0..240 {
                world.step(1. / 60.);
                let uv = meta.resolve_state(&world.snapshot());
                let x = (uv.u0 * atlas.width as f32).round() as u32;
                let y = (uv.v0 * atlas.height as f32).round() as u32;
                if y != spec.row * meta.frame_height
                    || !(spec.col_start..spec.col_start + spec.frames)
                        .contains(&(x / meta.frame_width))
                {
                    continue;
                }
                let visible = (y..y + meta.frame_height).any(|row| {
                    let start = ((row * atlas.width + x) * 4) as usize;
                    atlas.rgba[start..start + meta.frame_width as usize * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| pixel[3] != 0)
                });
                assert!(visible, "empty {clip} frame at {x}, {y}");
                return;
            }
            panic!("did not reach {clip}");
        };
        world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
        wait_for(&mut world, "probe");
        wait_for(&mut world, "backstep");
        for _ in 0..2 {
            world.push_input(GlobalInput::MouseDown(MouseButton::Left));
            world.push_input(GlobalInput::MouseUp(MouseButton::Left));
            world.step(0.1);
        }
        for clip in ["idle", "grin", "dance", "blink"] {
            wait_for(&mut world, clip);
        }
        world.push_input(GlobalInput::MouseDown(MouseButton::Right));
        world.push_input(GlobalInput::MouseUp(MouseButton::Right));
        for _ in 0..10 {
            world.step(1. / 60.);
        }
        // Galleon takes a beat to register a click before smiling.
        let state = world.snapshot();
        let frame = meta.resolve_state(&state);
        let row = (frame.v0 * atlas.height as f32).round() as u32 / meta.frame_height;
        assert_eq!(row, meta.animations["idle"].row);
        wait_for(&mut world, "grin");
    }

    #[test]
    fn galleon_shakes_keep_the_normal_sprite_pose() {
        use cat_core::{CatAction, GlobalInput};

        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/galleon/config.toml");
        let (config, _) = AppConfig::load(Some(&path));
        let SkinSource::ExternalSprite(atlas) = config.current.as_ref().unwrap().design().unwrap()
        else {
            panic!("expected Galleon's sprite skin");
        };
        let meta = &atlas.meta;
        for (right, left, ticks, action) in [
            (440., 200., 2, CatAction::SpinFall),
            (360., 260., 14, CatAction::Purr360),
        ] {
            let mut world = CatWorld::new(config.to_physics_params());
            world.set_behavior(meta.behavior.clone());
            world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
            for i in 0..7 {
                let x = if i % 2 == 0 { right } else { left };
                world.push_input(GlobalInput::PointerMove { x, y: 300. });
                for _ in 0..ticks {
                    world.step(1. / 60.);
                }
            }
            let state = world.snapshot();
            assert_eq!(state.action, action);
            assert!(state.reaction.is_none());
            let frame = meta.resolve_state(&state);
            let row = (frame.v0 * atlas.height as f32).round() as u32 / meta.frame_height;
            assert_eq!(row, meta.animations["shake"].row);
        }
    }

    #[test]
    fn character_example_guide_merges_the_sheet_and_behavior_into_a_working_skin() {
        use cat_core::{GlobalInput, MouseButton, SpriteSheetMeta};

        let guide = include_str!("../../../CHARACTER.md");
        let mut sheet = serde_json::Map::new();
        for block in guide.split("```json").skip(1) {
            let (raw, _) = block.split_once("```").unwrap();
            let fields: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(raw).unwrap();
            if fields.contains_key("animations") || fields.contains_key("behavior") {
                sheet.extend(fields);
            }
        }
        let meta = SpriteSheetMeta::from_json_str(&serde_json::to_string(&sheet).unwrap()).unwrap();
        let mut world = CatWorld::new(PhysicsParams::default());
        world.set_behavior(meta.behavior);
        world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
        assert_eq!(world.mood(), "悠闲");
        for expected in ["已对焦", "兴奋"] {
            world.push_input(GlobalInput::MouseDown(MouseButton::Left));
            world.push_input(GlobalInput::MouseUp(MouseButton::Left));
            world.step(0.1);
            assert_eq!(world.mood(), expected);
        }
        assert!(world.snapshot().reaction.is_some());
    }

    #[test]
    fn explicit_sheet_dimensions_must_match_png_but_metadata_is_still_optional() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("sprite.png");
        let meta = dir.path().join("sprite.toml");
        fs::write(&png, SHEET).unwrap();
        let legacy = SkinAtlas::load_from_files(&png, None).unwrap();
        assert_eq!((legacy.meta.sheet_width, legacy.meta.sheet_height), (2, 1));
        for (key, value, size) in [
            ("sheet_width = 2", "sheet_width = 1", "1×1"),
            ("sheet_height = 1", "sheet_height = 3", "2×3"),
        ] {
            fs::write(&meta, IDLE.replace(key, value)).unwrap();
            let err = SkinAtlas::load_from_files(&png, Some(&meta)).unwrap_err();
            assert!(err.contains("2×1") && err.contains(size), "{err}");
        }
        fs::write(&meta, IDLE).unwrap();
        assert!(SkinAtlas::load_from_files(&png, Some(&meta)).is_ok());
    }

    #[test]
    fn skin_reload_and_tray_switch_replace_rules_and_cancel_active_reactions() {
        use cat_core::{GlobalInput, MouseButton};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let meta = dir.path().join("sprite.json");
        fs::write(dir.path().join("sprite.png"), SHEET).unwrap();
        fs::write(
            &meta,
            r#"{
                "sheet_width":2,"sheet_height":1,"frame_width":1,"frame_height":1,
                "animations":{
                    "idle":{"row":0,"frames":1,"fps":1},
                    "smile":{"row":0,"col_start":1,"frames":1,"fps":1}
                },
                "behavior":{"initial_mood":"quiet","rules":[{
                    "on":"click_left","set_mood":"happy","play":[{"clip":"smile","seconds":1.0}]
                }]}
            }"#,
        )
        .unwrap();
        let config: AppConfig =
            toml::from_str("[skin]\nsprite_png='sprite.png'\nsprite_meta='sprite.json'").unwrap();
        let mut world = CatWorld::new(config.to_physics_params());
        world.push_input(GlobalInput::PointerMove { x: 50., y: 50. });
        let react = |world: &mut CatWorld| {
            let SkinSource::ExternalSprite(atlas) = config.load_skin(world, Some(&path)) else {
                panic!("valid character failed to load");
            };
            assert_eq!(world.mood(), "quiet");
            world.push_input(GlobalInput::MouseDown(MouseButton::Left));
            world.push_input(GlobalInput::MouseUp(MouseButton::Left));
            world.step(0.016);
            assert_eq!(world.mood(), "happy");
            assert_eq!(atlas.meta.resolve_state(&world.snapshot()).u0, 0.5);
        };
        let cleared = |world: &CatWorld| {
            assert_eq!(world.mood(), "calm");
            assert!(world.snapshot().reaction.is_none());
        };

        react(&mut world);
        activate_skin(&mut world, CatCoat::Orange, SkinSource::ProceduralVector);
        assert_eq!(world.coat, CatCoat::Orange);
        cleared(&world);

        react(&mut world);
        let mut legacy = config.clone();
        legacy.skin.sprite_meta = "sprite.toml".into();
        fs::write(dir.path().join("sprite.toml"), IDLE).unwrap();
        assert!(matches!(
            legacy.load_skin(&mut world, Some(&path)),
            SkinSource::ExternalSprite(_)
        ));
        cleared(&world);

        react(&mut world);
        fs::remove_file(&meta).unwrap();
        assert!(matches!(
            config.load_skin(&mut world, Some(&path)),
            SkinSource::ProceduralVector
        ));
        cleared(&world);
    }

    #[test]
    fn tray_edits_preserve_character_paths_relative_to_explicit_config() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        fs::write(
            &file,
            "[skin]\nsprite_png='sprite.png'\nsprite_meta='sprite.toml'",
        )
        .unwrap();
        fs::write(dir.path().join("sprite.png"), SHEET).unwrap();
        fs::write(
            dir.path().join("sprite.toml"),
            format!("{IDLE}\n[behavior]\ninitial_mood='quiet'"),
        )
        .unwrap();
        let (mut config, mut path) = AppConfig::load(Some(&file));
        config.set_language(Language::Ja, &mut path);
        config.set_scale(1.5, &mut path);
        assert_eq!(path.as_ref(), Some(&file));
        let (reloaded, path) = AppConfig::load(path.as_deref());
        let mut world = CatWorld::new(reloaded.to_physics_params());
        reloaded.load_skin(&mut world, path.as_deref());
        assert_eq!(world.mood(), "quiet");
    }

    #[test]
    fn display_language_round_trips_without_a_top_level_key() {
        for (raw, expected) in [
            ("", "auto"),
            ("[display]\nlanguage = 'zh-CN'", "zh-CN"),
            ("[display]\nlanguage = 'ja'", "ja"),
            ("[display]\nlanguage = 'en'", "en"),
            ("[display]\nlanguage = 'unknown'", "auto"),
        ] {
            let config: AppConfig = toml::from_str(raw).unwrap();
            let encoded = toml::Value::try_from(&config).unwrap();
            assert_eq!(
                encoded["display"]
                    .get("language")
                    .and_then(toml::Value::as_str),
                Some(expected)
            );
            assert!(encoded.get("language").is_none());
        }
    }

    #[test]
    fn switching_language_and_scale_keeps_both_settings_and_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pet.toml");
        let original = "[display]\r\nlanguage = \"en\" # UI\r\nfps_limit = 90\r\n[cat]\r\nscale = 0.5 # size\r\n[plugin]\r\nextra = 'keep'\r\n";
        fs::write(&file, original).unwrap();
        let (mut config, mut path) = AppConfig::load(Some(&file));
        assert_eq!(config.display.language, Language::En);
        config.set_language(Language::Ja, &mut path);
        assert_eq!(config.display.language, Language::Ja);
        config.set_scale(1.5, &mut path);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            original.replace("\"en\"", "\"ja\"").replace("0.5", "1.5")
        );
        let (reloaded, _) = AppConfig::load(path.as_deref());
        assert_eq!(reloaded.display.language, Language::Ja);
        assert_eq!(reloaded.display.fps_limit, 90);
        assert_eq!(reloaded.cat.scale, 1.5);
    }

    #[test]
    fn language_can_be_added_to_a_new_file_and_changed_after_rescaling() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("custom/pet.toml");
        let (mut config, mut path) = AppConfig::load(Some(&file));
        config.set_language(Language::Zh, &mut path);
        let saved = fs::read_to_string(&file)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap();
        assert_eq!(saved["display"]["language"].as_str(), Some("zh-CN"));
        assert_eq!(saved.len(), 1);
        config.set_scale(1.25, &mut path);
        config.set_language(Language::Auto, &mut path);
        let (reloaded, _) = AppConfig::load(path.as_deref());
        assert_eq!(reloaded.display.language, Language::Auto);
        assert_eq!(reloaded.cat.scale, 1.25);
    }

    #[test]
    fn unknown_language_keeps_other_settings_and_malformed_files_are_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("custom.toml");
        fs::write(&file, "display = { language = 'unknown', fps_limit = 120 }").unwrap();
        let (mut config, mut path) = AppConfig::load(Some(&file));
        assert_eq!(config.display.language, Language::Auto);
        assert_eq!(config.display.fps_limit, 120);
        let invalid = "[display\nlanguage='ja'\n";
        fs::write(&file, invalid).unwrap();
        config.set_language(Language::En, &mut path);
        assert_eq!(config.display.language, Language::En);
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        assert_eq!(
            AppConfig::load(Some(&file)).0.display.language,
            Language::Auto
        );
    }

    #[cfg(unix)]
    #[test]
    fn adding_language_to_an_inline_table_preserves_the_symlink_and_comments() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("actual.toml");
        let link = dir.path().join("personal.toml");
        fs::write(&file, "display = { fps_limit = 120, extra = 42 } # keep\n").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let (mut config, mut path) = AppConfig::load(Some(&link));
        config.set_language(Language::Ja, &mut path);
        assert!(link.is_symlink());
        assert_eq!(path.as_deref(), Some(link.as_path()));
        let raw = fs::read_to_string(&file).unwrap();
        assert!(raw.contains("# keep"));
        let saved = raw.parse::<toml::Table>().unwrap();
        assert_eq!(saved["display"]["extra"].as_integer(), Some(42));
        let (reloaded, _) = AppConfig::load(Some(&file));
        assert_eq!(reloaded.display.language, Language::Ja);
        assert_eq!(reloaded.display.fps_limit, 120);
    }

    #[test]
    fn loaded_scale_is_finite_and_shared_by_rendering_and_motion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pet.toml");
        for (raw, expected) in [("nan", 1.0), ("0.1", 0.35), ("4.2", 3.0), ("1.34", 1.34)] {
            std::fs::write(&path, format!("[cat]\nscale = {raw}\n")).unwrap();
            let (config, _) = AppConfig::load(Some(&path));
            assert_eq!(config.cat.scale, expected);
            assert_eq!(config.to_physics_params().cat_scale, expected);
        }
    }

    #[test]
    fn tray_scale_updates_only_the_selected_key_in_the_latest_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("personal.toml");
        std::fs::write(&path, "[cat]\nscale = 0.8\n").unwrap();
        let (mut config, mut active_path) = AppConfig::load(Some(&path));
        let edited = "# hi\r\n[cat]\r\nscale  =  0.9 # size\r\n[plugin]\r\nfoo = 'keep'\r\n";
        std::fs::write(&path, edited).unwrap();
        assert_eq!(config.set_scale(1.25, &mut active_path), 1.25);
        assert_eq!(config.cat.scale, 1.25);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            edited.replace("0.9", "1.25")
        );
        assert_eq!(AppConfig::load(Some(&path)).0.cat.scale, 1.25);
    }

    #[test]
    fn minimum_preset_round_trips_without_floating_point_noise() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pet.toml");
        let (mut config, mut active_path) = AppConfig::load(Some(&path));
        config.set_scale(0.35, &mut active_path);
        let data = fs::read_to_string(&path).unwrap();
        let saved = data.parse::<toml::Table>().unwrap();
        assert_eq!(saved["cat"]["scale"].as_float(), Some(0.35));
    }

    #[test]
    fn tray_scale_creates_an_explicit_config_and_respects_inline_cat_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom/pet.toml");
        let (mut config, mut active_path) = AppConfig::load(Some(&path));
        config.set_scale(0.5, &mut active_path);
        let data = std::fs::read_to_string(&path).unwrap();
        assert_eq!(toml::from_str::<AppConfig>(&data).unwrap().cat.scale, 0.5);
        assert!(!data.contains("preset"));
        std::fs::write(&path, "cat = { offset_y = 7.0 } # keep\n").unwrap();
        config.set_scale(2.0, &mut active_path);
        let reloaded = AppConfig::load(Some(&path)).0;
        assert_eq!(reloaded.cat.scale, 2.0);
        assert_eq!(reloaded.cat.offset_y, 7.0);
        assert!(std::fs::read_to_string(&path).unwrap().contains("# keep"));
    }

    #[test]
    fn tray_scale_still_applies_without_replacing_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.toml");
        for invalid in ["[cat\n", "[cat]\nscale = 'small'\n", "cat = false\n"] {
            std::fs::write(&path, invalid).unwrap();
            let (mut config, mut active_path) = AppConfig::load(Some(&path));
            config.set_scale(1.5, &mut active_path);
            assert_eq!(config.cat.scale, 1.5);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
        }
    }

    #[test]
    fn tray_scale_never_overwrites_a_read_only_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("readonly.toml");
        let original = "cat.scale = 1.2\n";
        std::fs::write(&path, original).unwrap();
        let permissions = std::fs::metadata(&path).unwrap().permissions();
        let mut readonly = permissions.clone();
        readonly.set_readonly(true);
        std::fs::set_permissions(&path, readonly).unwrap();
        let (mut config, mut active_path) = AppConfig::load(Some(&path));
        config.set_scale(2.0, &mut active_path);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(config.cat.scale, 2.0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn tray_scale_writes_through_a_symlink_without_replacing_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actual.toml");
        let link = dir.path().join("personal.toml");
        std::fs::write(&path, "cat.scale = 0.5\n").unwrap();
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let (mut config, mut active_path) = AppConfig::load(Some(&link));
        config.set_scale(1.75, &mut active_path);
        assert!(link.is_symlink());
        assert_eq!(AppConfig::load(Some(&path)).0.cat.scale, 1.75);
    }

    #[test]
    fn tray_scale_without_config_survives_restart_in_user_directory() {
        // 子进程使用隔离的工作目录和用户目录，不改变并行测试的环境变量。
        if let Some(home) = std::env::var_os("CAT_CURSOR_TEST_HOME") {
            assert_eq!(std::env::var_os("HOME"), Some(home.clone()));
            assert_eq!(std::env::var_os("APPDATA"), Some(home));
            let (mut config, mut path) = AppConfig::load(None);
            assert!(path.is_none());
            assert_eq!(config.resolved_coat(), CatCoat::MaineCoon);
            config.set_scale(0.75, &mut path);
            assert!(path.is_some());
            let (restarted, _) = AppConfig::load(None);
            assert_eq!(restarted.cat.scale, 0.75);
            assert_eq!(restarted.resolved_coat(), CatCoat::MaineCoon);
            let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/galleon-cel");
            skins::install_local(&skins::home().unwrap(), &example).unwrap();
            AppConfig::select(&mut path, "galleon-cel").unwrap();
            let (mut selected, _) = AppConfig::load(None);
            selected.set_scale(0.5, &mut path);
            let (selected, _) = AppConfig::load(None);
            let mut world = CatWorld::new(selected.to_physics_params());
            assert_eq!(selected.cat.scale, 0.5);
            assert!(matches!(
                selected.load_skin(&mut world, path.as_deref()),
                SkinSource::Cel(_)
            ));
            AppConfig::select(&mut path, "builtin:black").unwrap();
            assert_eq!(AppConfig::load(None).0.resolved_coat(), CatCoat::Black);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        let outcome = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("tray_scale_without_config_survives_restart_in_user_directory")
            .current_dir(dir.path())
            .env("CAT_CURSOR_TEST_HOME", &user)
            .env("HOME", &user)
            .env("APPDATA", &user)
            .output()
            .unwrap();
        assert!(outcome.status.success(), "{outcome:?}");
        assert!(!dir.path().join("config.toml").exists());
        #[cfg(not(target_os = "windows"))]
        let user = user.join(".config");
        let path = user.join("cat-cursor/config.toml");
        assert_eq!(AppConfig::load(Some(&path)).0.cat.scale, 0.75);
    }

    #[test]
    fn example_config_parses_cleanly() {
        let raw = include_str!("../../../config.example.toml");
        let parsed: AppConfig = toml::from_str(raw).expect("config.example.toml should parse");
        assert!(parsed.display.show_cat);
        assert!(parsed.display.dynamic_fps);
        assert_eq!(parsed.display.idle_fps, 30);
        assert_eq!(parsed.display.sleep_fps, 15);
        assert_eq!(parsed.cat.follow.resolve(), (FollowTuning::default(), None));
        assert_eq!(parsed.resolved_dot_mode(), DotMode::Off);
        assert_eq!(parsed.resolved_coat(), CatCoat::MaineCoon);
        assert_eq!(parsed.to_physics_params(), PhysicsParams::default());
    }

    #[test]
    fn missing_coat_and_broken_assets_fall_back_to_shaoye_unless_overridden() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (skin, expected) in [
            ("", CatCoat::MaineCoon),
            ("preset = ''", CatCoat::MaineCoon),
            ("preset = 'unknown'", CatCoat::MaineCoon),
            ("sprite_png = 'missing.png'", CatCoat::MaineCoon),
            (
                "preset = 'black'\nsprite_png = 'missing.png'",
                CatCoat::Black,
            ),
            ("active = 'builtin:black'", CatCoat::Black),
            (
                "active = 'builtin:orange'\npreset = 'black'",
                CatCoat::Orange,
            ),
        ] {
            let source = format!("[skin]\n{skin}\n");
            fs::write(&path, &source).unwrap();
            let (config, _) = AppConfig::load(Some(&path));
            let mut world = CatWorld::new(config.to_physics_params());
            world.coat = CatCoat::Calico;
            assert!(matches!(
                config.load_skin(&mut world, Some(&path)),
                SkinSource::ProceduralVector
            ));
            assert_eq!(world.snapshot().coat, expected, "{skin}");
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
        }
    }

    #[test]
    fn partial_config_keeps_explicit_offsets_and_matches_render_scale_limits() {
        let parsed: AppConfig = toml::from_str("[cat]\noffset_x = 30.0\nscale = 5.0").unwrap();
        assert_eq!(
            parsed.to_physics_params(),
            PhysicsParams {
                anchor_offset: (30.0, 0.0),
                cat_scale: 3.0,
                ..PhysicsParams::default()
            }
        );
    }

    #[test]
    fn follow_overrides_can_restore_old_close_feel_without_a_mode_switch() {
        let legacy: AppConfig = toml::from_str(
            "[cat.follow]\nspeed = 9000\ntrack_path = false\nfatigue = 0\nkeep_distance = 0\ngive_way_scale = 0\n",
        )
        .unwrap();
        let (tuning, speed) = legacy.cat.follow.resolve();
        assert_eq!(
            tuning,
            FollowTuning {
                track_path: false,
                fatigue: 0.,
                keep_distance: 0.,
                give_way_scale: 0.,
            }
        );
        assert_eq!(speed, Some(9000.));
        let mut world = CatWorld::new(legacy.to_physics_params());
        activate_skin(&mut world, CatCoat::MaineCoon, SkinSource::ProceduralVector);
        legacy.apply_follow(&mut world);
        assert_eq!(world.follow(), tuning);
        assert_eq!(world.movement().run, 9000.);

        let natural: AppConfig = toml::from_str("[cat.follow]\nspeed = 0\n").unwrap();
        assert_eq!(
            natural.cat.follow.resolve(),
            (FollowTuning::default(), None)
        );

        let tuned: AppConfig = toml::from_str(
            "[cat.follow]\nspeed = 2400\ntrack_path = true\nfatigue = 0.25\nkeep_distance = 10\ngive_way_scale = 0.5\n",
        )
        .unwrap();
        assert_eq!(
            tuned.cat.follow.resolve(),
            (
                FollowTuning {
                    track_path: true,
                    fatigue: 0.25,
                    keep_distance: 10.,
                    give_way_scale: 0.5,
                },
                Some(2400.)
            )
        );
    }

    #[test]
    fn dynamic_fps_uses_idle_and_sleep_levels_and_pointer_activity() {
        use cat_core::GlobalInput;
        let display = DisplayConfig {
            fps_limit: 60,
            dynamic_fps: true,
            idle_fps: 30,
            sleep_fps: 15,
            ..Default::default()
        };
        let mut world = CatWorld::new(PhysicsParams::default());
        assert_eq!(display.target_fps(&world.snapshot(), false), 15);
        world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
        world.step(1. / 60.);
        let active = world.snapshot();
        assert_eq!(display.target_fps(&active, true), 60);
        let mut saw_idle = false;
        let mut saw_sleep = false;
        for _ in 0..(60 * 16) {
            world.step(1. / 60.);
            let s = world.snapshot();
            if s.action == CatAction::Sleep && display.target_fps(&s, false) == 15 {
                saw_sleep = true;
            }
            if matches!(s.action, CatAction::Idle | CatAction::Sit)
                && s.movement_mode == MovementMode::Idle
                && s.cat_vel.0.hypot(s.cat_vel.1) <= 1.
                && s.retreat_progress.is_none()
                && display.target_fps(&s, false) == 30
            {
                saw_idle = true;
            }
        }
        assert!(
            saw_idle && saw_sleep,
            "saw_idle={saw_idle} saw_sleep={saw_sleep}"
        );
        let asleep = world.snapshot();
        assert_eq!(display.target_fps(&asleep, true), 60);
        let fixed = DisplayConfig {
            dynamic_fps: false,
            ..display.clone()
        };
        assert_eq!(fixed.target_fps(&asleep, false), 60);
    }
}
