use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use cat_core::i18n::{Language, set_locale};
use cat_core::{CatCoat, DotMode, PhysicsParams, tr};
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
    #[serde(default)]
    pub language: Language,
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
            language: Language::Auto,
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
#[serde(default)]
pub struct CatSectionConfig {
    pub offset_x: f32,
    pub offset_y: f32,
    pub scale: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub sit_after_secs: f32,
    pub idle_sleep_secs: f32,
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
fn default_preset() -> String {
    "black".to_string()
}

fn normalized_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.35, 3.0)
    } else {
        PhysicsParams::default().cat_scale
    }
}

impl AppConfig {
    fn user_config_path() -> Option<PathBuf> {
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
            set_locale(Language::Auto.resolve());
            info!(
                "{}",
                tr!(
                    "未发现 config.toml，使用默认配置运行（小黑猫矢量皮肤，定位圆点关闭）",
                    "config.toml が見つからないため、初期設定を使用します（黒猫、カーソルの目印はオフ）",
                    "No config.toml found. Using defaults (black cat, pointer dot off)."
                )
            );
            return (Self::default(), None);
        };
        match std::fs::read_to_string(&cfg_path) {
            Ok(content) => match toml::from_str::<Self>(&content) {
                Ok(mut parsed) => {
                    set_locale(parsed.display.language.resolve());
                    parsed.cat.scale = normalized_scale(parsed.cat.scale);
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

    /// 先在本次会话应用大小，保存失败时不影响当前动画。
    pub fn set_scale(&mut self, scale: f32, path: &mut Option<PathBuf>) -> f32 {
        self.cat.scale = normalized_scale(scale);
        // 先按 f32 的有效精度格式化，避免直接扩展为 f64 写出精度噪声。
        Self::persist(path, "cat", "scale", &format!("{:?}", self.cat.scale));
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
                info!(path = %png_path.display(), "{}", tr!(
                    "已加载自定义外部猫咪精灵图",
                    "猫のカスタムスプライトを読み込みました",
                    "Loaded the custom cat sprite."
                ));
                SkinSource::ExternalSprite(atlas)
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
            config.set_scale(0.75, &mut path);
            assert!(path.is_some());
            assert_eq!(AppConfig::load(None).0.cat.scale, 0.75);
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
        assert_eq!(parsed.resolved_dot_mode(), DotMode::Off);
        assert_eq!(parsed.resolved_coat(), CatCoat::Black);
        assert_eq!(parsed.to_physics_params(), PhysicsParams::default());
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
}
