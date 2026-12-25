mod config;
mod platform;
mod tray;

use std::path::PathBuf;

use tracing_subscriber::EnvFilter;

use crate::config::AppConfig;

fn main() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,wgpu_core=warn,wgpu_hal=warn,naga=warn"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let mut config_arg: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--config" => {
                if let Some(p) = args.next() {
                    config_arg = Some(PathBuf::from(p));
                }
            }
            "-h" | "--help" => {
                println!(
                    "cat-cursor — 跨平台透明悬浮猫咪光标\n\n用法:\n  cat-cursor [--config <config.toml>]\n"
                );
                return;
            }
            _ => {}
        }
    }

    let (config, resolved_path) = AppConfig::load(config_arg.as_deref());
    if let Err(err) = platform::run(config, resolved_path) {
        tracing::error!(%err, "cat-cursor 运行终止");
        std::process::exit(1);
    }
}
