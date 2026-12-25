use std::path::{Path, PathBuf};

use cat_core::{CatCoat, DotMode, PhysicsParams};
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayConfig {
    #[serde(default = "default_true")]
    pub show_cat: bool,
    /// 兼容旧版配置字段；优先使用 [dot].mode
    #[serde(default)]
    pub show_dot: Option<bool>,
    #[serde(default = "default_fps")]
    pub fps_limit: u32,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            show_cat: true,
            show_dot: None,
            fps_limit: 60,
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
pub struct CatSectionConfig {
    #[serde(default = "default_offset")]
    pub offset_x: f32,
    #[serde(default = "default_offset")]
    pub offset_y: f32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_stiffness")]
    pub spring_stiffness: f32,
    #[serde(default = "default_damping")]
    pub spring_damping: f32,
    #[serde(default = "default_sit_after")]
    pub sit_after_secs: f32,
    #[serde(default = "default_idle_sleep")]
    pub idle_sleep_secs: f32,
}

impl Default for CatSectionConfig {
    fn default() -> Self {
        Self {
            offset_x: default_offset(),
            offset_y: default_offset(),
            scale: default_scale(),
            spring_stiffness: default_stiffness(),
            spring_damping: default_damping(),
            sit_after_secs: default_sit_after(),
            idle_sleep_secs: default_idle_sleep(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinConfig {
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
const fn default_offset() -> f32 {
    30.0
}
const fn default_scale() -> f32 {
    1.0
}
const fn default_stiffness() -> f32 {
    170.0
}
const fn default_damping() -> f32 {
    20.5
}
const fn default_sit_after() -> f32 {
    1.8
}
const fn default_idle_sleep() -> f32 {
    5.5
}
fn default_preset() -> String {
    "black".to_string()
}

impl AppConfig {
    pub fn resolve_default_path() -> Option<PathBuf> {
        let local = PathBuf::from("config.toml");
        if local.is_file() {
            return Some(local);
        }
        #[cfg(target_os = "windows")]
        if let Ok(appdata) = std::env::var("APPDATA") {
            let p = PathBuf::from(appdata).join("cat-cursor").join("config.toml");
            if p.is_file() {
                return Some(p);
            }
        }
        #[cfg(not(target_os = "windows"))]
        if let Ok(home) = std::env::var("HOME") {
            let p = PathBuf::from(home)
                .join(".config")
                .join("cat-cursor")
                .join("config.toml");
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    pub fn load(explicit_path: Option<&Path>) -> (Self, Option<PathBuf>) {
        let path = explicit_path
            .map(Path::to_path_buf)
            .or_else(Self::resolve_default_path);
        let Some(cfg_path) = path else {
            info!("未发现 config.toml，使用默认配置运行（小黑猫矢量皮肤，定位球关闭）");
            return (Self::default(), None);
        };
        match std::fs::read_to_string(&cfg_path) {
            Ok(content) => match toml::from_str::<Self>(&content) {
                Ok(parsed) => {
                    info!(path = %cfg_path.display(), "已加载配置文件");
                    (parsed, Some(cfg_path))
                }
                Err(err) => {
                    warn!(path = %cfg_path.display(), %err, "配置文件解析失败，回退至默认配置");
                    (Self::default(), Some(cfg_path))
                }
            },
            Err(err) => {
                warn!(path = %cfg_path.display(), %err, "无法读取配置文件，回退至默认配置");
                (Self::default(), Some(cfg_path))
            }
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
            spring_stiffness: self.cat.spring_stiffness.clamp(20.0, 800.0),
            spring_damping: self.cat.spring_damping.clamp(4.0, 120.0),
            sit_after_secs: self.cat.sit_after_secs.max(0.4),
            idle_sleep_secs: self.cat.idle_sleep_secs.max(1.0),
            ..PhysicsParams::default()
        }
    }

    pub fn to_dot_style(&self) -> DotStyle {
        DotStyle {
            radius: self.dot.radius.clamp(1.0, 32.0),
            stroke_width: self.dot.stroke_width.clamp(0.0, 8.0),
            fill_rgba: self.dot.fill_rgba,
            stroke_rgba: self.dot.stroke_rgba,
        }
    }

    pub fn load_skin(&self, base_dir: Option<&Path>) -> SkinSource {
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
                info!(path = %png_path.display(), "已加载自定义外部猫咪精灵图");
                SkinSource::ExternalSprite(atlas)
            }
            Err(err) => {
                warn!(%err, "外部精灵图加载失败，回退至内置实时 3D 骨骼矢量皮肤");
                SkinSource::ProceduralVector
            }
        }
    }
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

    #[test]
    fn example_config_parses_cleanly() {
        let raw = include_str!("../../../config.example.toml");
        let parsed: AppConfig = toml::from_str(raw).expect("config.example.toml should parse");
        assert!(parsed.display.show_cat);
        assert_eq!(parsed.resolved_dot_mode(), DotMode::Off);
        assert_eq!(parsed.resolved_coat(), CatCoat::Black);
        assert_eq!(parsed.cat.offset_x, 30.0);
        assert_eq!(parsed.cat.offset_y, 30.0);
    }
}
