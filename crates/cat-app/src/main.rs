mod config;
mod platform;
mod tray;

use std::path::PathBuf;

use cat_core::i18n::{Language, current_locale};
use cat_core::tr;
use tracing_subscriber::EnvFilter;

use crate::config::AppConfig;

fn main() {
    let mut config_arg = None;
    let mut help = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-c" | "--config") => {
                if let Some(p) = args.next() {
                    config_arg = Some(PathBuf::from(p));
                }
            }
            Some("-h" | "--help") => help = true,
            _ => {}
        }
    }

    if !help {
        let filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info,wgpu_core=warn,wgpu_hal=warn,naga=warn"));
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let (config, resolved_path) = AppConfig::load(config_arg.as_deref());
    if help {
        print_help();
        return;
    }

    if let Err(err) = platform::run(config, resolved_path) {
        tracing::error!(%err, "{}", tr!(
            "cat-cursor 运行终止",
            "cat-cursor が異常終了しました",
            "cat-cursor stopped unexpectedly",
        ));
        std::process::exit(1);
    }
}

fn print_help() {
    let locale = current_locale();
    let description = locale.text(
        "跟随光标的桌面猫咪",
        "カーソルを追いかけるデスクトップの猫",
        "A desktop cat that follows your pointer",
    );
    let usage = locale.text("用法", "使い方", "Usage");
    let settings = locale.text(
        "在托盘的「语言 / Language」菜单中选择语言，或在配置文件的 [display] 下设置 language。",
        "トレイの「言語 / Language」メニューまたは設定ファイルの [display] にある language で表示言語を変更できます。",
        "Choose Language in the tray menu or set language under [display] in your configuration file.",
    );
    let config = locale.text(
        "指定配置文件",
        "設定ファイルを指定",
        "Use this configuration file",
    );
    let help = locale.text("显示帮助", "ヘルプを表示", "Show help");
    println!(
        "cat-cursor — {description}\n\n{usage}\n  cat-cursor [--config <config.toml>] [--help]"
    );
    println!("\n  -c, --config <config.toml>  {config}\n  -h, --help                  {help}");
    println!("\n{settings}");
    for language in Language::ALL {
        println!("  {:6} {}", language.code(), language.label(locale));
    }
}
