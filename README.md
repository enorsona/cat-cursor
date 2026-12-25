# cat-cursor

跨平台 Rust 透明悬浮层互动猫咪光标桌面应用（Linux Hyprland / macOS / Windows）。

灵感参考 [cat-cursor-xi.vercel.app](https://cat-cursor-xi.vercel.app/)，采用纯 Rust 三层 Workspace 架构，结合实时 3D 投影骨骼与 `tiny-skia` 2× 矢量贴纸渲染，实现 60 FPS 全屏透明置顶、100% 鼠标穿透的丝滑桌面猫伴侣。

## 核心特性

- **实时 3D 骨骼矢量贴纸猫**：22° 俯角正交投影、360° 连续平滑转向与压弯侧倾、2 骨 IK 四肢步态、12 节惯性摆动尾巴、均匀 `#F6F6F3` 贴纸白边与地面软影。
- **丰富多变的交互动作**：
  - 移动追随：平滑弹簧物理（默认锚点偏移 `(+30, +30)`），按速度自动切换**碎步行走**与**腾跃奔跑**。
  - 鼠标点击：左键拍左爪、右键拍右爪、中键双爪起跳，伴随柔和地面涟漪。
  - 滚轮滚动：团成毛球按滚轮方向连续翻滚。
  - 双档摇晃检测：**轻柔摇晃**触发开心 360° 咕噜转圈 + 飘升粉红爱心；**剧烈甩动**触发腾空旋转翻肚皮 + 晕眩螺旋眼 + 绕圈金星。
  - 静止休息：自动依次进入**端坐 → 趴下入睡（飘浮 zZZ）**，移动鼠标立刻伸懒腰惊醒。
- **6 套内置皮肤实时热切 + 外部皮肤支持**：托盘菜单一键无重启切换 **小黑猫（默认）**、**橘猫条纹**、**奶牛猫**、**三花猫**、**暹罗猫**、**白团子（异瞳）**，托盘图标同步变色；也支持在 `config.toml` 配置外部 PNG 精灵图 + TOML/JSON 帧配置。
- **三档定位圆点模式**：默认「关闭」（避免与系统光标重叠），支持托盘随时切换为「智能淡入」（小猫落后超过 72px 或转圈时柔和淡入三层同心灰环）或「常驻高对比度白芯黑边圆点」。

## 目录结构

```text
cat-cursor/
├── Cargo.toml                  # Workspace 根配置 (Rust 2024 edition)
├── config.example.toml         # 完整示例配置
└── crates/
    ├── cat-core/               # 100% 跨平台：360° 弹簧物理、13 态状态机、双摇晃检测、精灵帧调度
    ├── cat-render/             # 100% 跨平台：wgpu 透明渲染 + tiny-skia 3D 骨骼贴纸猫 + SDF 圆点/涟漪
    └── cat-app/                # 平台壳：Hyprland (layer-shell + IPC + evdev)、Windows/macOS (winit)、托盘与配置
```

## 快速开始

从 [Releases](../../releases) 下载对应平台的压缩包解压运行，或本地源码编译：

```sh
cargo test --workspace
cargo build --release

# 可选：自定义配置
cp config.example.toml config.toml
./target/release/cat-cursor --config config.toml
```

### 各平台实现说明

- **Linux (Hyprland)**：`smithay-client-toolkit` (`wlr-layer-shell`, `Layer::Overlay`, `exclusive_zone(-1)`) + 空 `wl_region` 鼠标穿透；直连 `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock` 查询 `cursorpos` 与 `j/monitors` 多屏偏移；后台 `evdev` 监听全局按键/滚轮（无 `/dev/input` 权限时优雅降级并提示加入 `input` 组）；纯 Rust `ksni` D-Bus 托盘。
- **macOS**：`winit` 透明无边框置顶窗口（`ActivationPolicy::Accessory` 无 Dock 图标）+ `NSWindowCollectionBehavior`（`CanJoinAllSpaces | FullScreenAuxiliary`）跨桌面与全屏置顶 + AppKit 全局光标/点击/滚轮监听。
- **Windows**：`winit` 透明无边框置顶窗口 + `WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT` 隐藏任务栏与 Alt-Tab 穿透 + `rdev` / `GetCursorPos` 全局输入监听。

## License

[MIT](LICENSE)
