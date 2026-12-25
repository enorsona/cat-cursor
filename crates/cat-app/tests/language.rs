use std::process::Command;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn automatic_language_honors_system_order_and_manual_override() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    for (languages, preference, usage) in [
        ("fr:ja-JP:en", "auto", "使い方"),
        ("zh-Hans:ja", "auto", "用法"),
        ("fr:de", "auto", "Usage"),
        ("ja", "en", "Usage"),
    ] {
        std::fs::write(&config, format!("[display]\nlanguage = '{preference}'")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_cat-cursor"));
        #[cfg(target_os = "macos")]
        command
            .arg("-AppleLanguages")
            .arg(format!("({})", languages.replace(':', ",")));
        #[cfg(target_os = "linux")]
        command
            .env("LANGUAGE", languages)
            .env("LC_ALL", "C")
            .env_remove("LC_MESSAGES")
            .env_remove("LANG");
        let output = command
            .current_dir(dir.path())
            .arg("--help")
            .output()
            .unwrap();
        assert!(output.status.success());
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(help.contains(usage), "{languages} / {preference}: {help}");
    }
}

#[test]
fn help_uses_the_config_language_in_either_argument_order() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("语言 設定.toml");
    for (tag, usage) in [("ja-JP", "使い方"), ("en", "Usage"), ("zh-CN", "用法")] {
        let source = format!("[display]\nlanguage = \"{tag}\"\n");
        std::fs::write(&config, &source).unwrap();
        for args in [
            ["--help", "--config", "语言 設定.toml"],
            ["-c", "语言 設定.toml", "-h"],
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_cat-cursor"))
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            let help = String::from_utf8(output.stdout).unwrap();
            assert!(help.starts_with("cat-cursor"), "{help}");
            assert!(help.contains(usage), "{help}");
            assert!(
                help.contains("--config")
                    && help.contains("zh-CN")
                    && help.contains("ja")
                    && help.contains("en")
            );
            assert_eq!(std::fs::read_to_string(&config).unwrap(), source);
        }
    }
}
