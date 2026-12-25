#[cfg(target_os = "linux")]
pub mod hyprland;

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub mod win_mac;

mod mouse;

use std::path::PathBuf;

use crate::config::AppConfig;

pub fn run(config: AppConfig, config_path: Option<PathBuf>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        hyprland::run(config, config_path)
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        win_mac::run(config, config_path)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (config, config_path);
        Err(cat_core::tr!(
            "当前目标平台暂未受支持",
            "このプラットフォームはサポートされていません",
            "This platform is not supported"
        )
        .to_owned())
    }
}
