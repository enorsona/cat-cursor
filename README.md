# cat-cursor

[简体中文](README.md) · [日本語](README.ja.md) · [English](README.en.md)

猫咪会跟着桌面光标走动，在你点击时伸爪拍向光标。支持 Linux Hyprland、macOS 和 Windows。透明置顶窗口保留系统光标，点击、拖动和滚轮操作继续交给原应用。

动作和交互参考 [Cat Cursor](https://cat-cursor-xi.vercel.app/) 的 [16 个动画片段](https://cat-cursor-xi.vercel.app/#sheet)。内置皮肤使用 22° 俯角投影，按移动速度调整步幅、头部朝向和尾巴摆动。转身时四肢、耳朵和眼睛会随视角互相遮挡。

## 界面语言

在托盘的「语言 / Language」菜单中选择「跟随系统」「简体中文」「日本語」或「English」，立即生效。默认按系统语言偏好顺序选择第一个支持的语言，找不到时使用英语。从 v0.3.0 起，内置皮肤的喵叫气泡也会切换语言。

也可以在 `config.toml` 中设置 `language`，可选值为 `"auto"`（跟随系统）、`"zh-CN"`（简体中文）、`"ja"`（日语）和 `"en"`（英语）。

```toml
[display]
language = "auto"
```

手动修改配置后，在托盘中选择「重载配置与外部皮肤」。运行 `cat-cursor --config config.toml --help` 可查看对应语言的命令行帮助。

## 鼠标操作

| 操作 | 猫咪的反应 |
| --- | --- |
| 左键 | 抬左爪拍向光标 |
| 右键或 Ctrl＋左键 | 抬右爪，60 毫秒内重复的右击只触发一次 |
| 中键（按下滚轮） | 跳起后双爪一起拍下，涟漪更大 |
| 前进、后退等侧键 | 不触发拍爪 |
| 按住左键拖动超过 10 个逻辑像素 | 伸爪抓住目标，松开后恢复跟随 |
| 纵向或横向滚动 | 沿位移较大的轴翻滚，滚快时加速，反向时换向，停下后回正 |
| Ctrl＋滚轮 | 不触发翻滚，保留原应用的缩放操作 |
| 小幅来回摇动 | 开心转圈，冒出金色爱心 |
| 快速大幅甩动 | 腾空翻倒，出现螺旋眼和绕头的星星 |

按下鼠标就开始蓄力，松开不会中断拍击。以 60 FPS 下静止单击为例，左右键在第 11 帧落爪，中键在第 13 帧落爪。涟漪从落爪时开始扩散。连点时动作会加速衔接，远距离跳转后点击则会先追上光标。

默认静止约 1 秒后坐下，2.2 秒时开始趴下，约 3.7 秒时睡着。轻移光标会伸懒腰醒来，大幅移动会直接跃起追赶。

桌面版把网页里抓毛线球或拖动页面物件的动作映射到左键拖动。托盘的「预览动画」可以播放「加载中」和「喵叫（无声）」，无需接管键盘快捷键或音量键。

## 外观与设置

- 从托盘「切换皮肤」中选择小黑猫（默认）、橘猫、奶牛猫、三花猫、暹罗猫、白团子或缅因猫（少爷）。要在启动时显示银灰虎斑缅因猫，在 `[skin]` 下设置 `preset = "maine_coon"`。
- 从「桌宠大小」选择 35% 到 300% 的 10 个档位，立即生效。需要其他比例时可以在 `[cat]` 下设置 `scale = 0.85` 等自定义值，并选择「重载配置与外部皮肤」。
- 大小和语言会自动保存到当前配置文件。未指定 `--config` 时优先读取工作目录中的 `config.toml`，其次读取用户配置。首次调整大小或语言且没有配置时，在 macOS 和 Linux 创建 `~/.config/cat-cursor/config.toml`，在 Windows 创建 `%APPDATA%/cat-cursor/config.toml`。配置不可写时，本次调整仅在当前进程生效。
- 猫咪靠近屏幕边缘时会向内调整，通常保留 8 个逻辑像素的空隙。光标、定位点和涟漪仍在实际点击位置。macOS 会跟随光标切换显示器，按各屏的可见工作区避开菜单栏和 Dock。
- 可以在 `config.toml` 中指定外部 PNG 精灵图和 TOML/JSON 帧配置。旧图集缺少 `stretch`、`loading` 或 `meow` 时会回退到 `idle`。
- `cat.offset_x` 和 `cat.offset_y` 默认都是 0，前爪以光标为目标。旧配置里的偏移仍会叠加到目标上。要按新默认值对准光标，请移除旧偏移或将两项改为 0。
- 定位圆点默认关闭。智能模式会在落爪目标偏差超过 70 个逻辑像素时淡入定位环，转圈和翻倒时阈值为 16。常驻模式显示白芯黑边圆点。

## 目录结构

```text
cat-cursor/
├── Cargo.toml                  # Workspace 根配置 (Rust 2024 edition)
├── config.example.toml         # 完整示例配置
└── crates/
    ├── cat-core/               # 光标跟随、16 种动作、按键队列、摇晃检测与精灵帧调度
    ├── cat-render/             # 3D 骨骼姿态、表面与贴纸绘制、wgpu 透明合成
    └── cat-app/                # 平台输入、透明窗口、托盘与配置
```

## 快速开始

从 [GitHub Releases](https://github.com/enorsona/cat-cursor/releases) 下载对应平台的压缩包解压运行，也可用以下命令在本地编译运行。

```sh
cargo test --workspace
cargo build --release
./target/release/cat-cursor

# 可选：自定义配置
cp config.example.toml config.toml
./target/release/cat-cursor --config config.toml
```

### 各平台实现说明

- **Linux (Hyprland)** 通过 layer-shell 创建鼠标穿透的悬浮层，使用 Hyprland IPC 查询光标位置。点击与滚轮需要相应的 evdev 设备读取权限。使用独立键盘时，只在左键按下或滚动时查询 Ctrl 状态。无法读取指针设备时，仅跟随光标移动。
- **macOS** 使用 AppKit 的全局鼠标监听器和无边框窗口，支持跨桌面和全屏显示。
- **Windows** 通过 winit 创建置顶穿透窗口，使用 rdev 接收鼠标事件，以 GetCursorPos 补齐光标位置。启动时先隐藏窗口，提交第一帧透明画面后再显示。双显卡设备优先使用支持透明合成的低功耗显卡。如果没有可用的透明交换链，会自动使用 Windows 分层窗口。切换显示缩放比例后会重新应用置顶和鼠标穿透样式。

## License

[MIT](LICENSE)
