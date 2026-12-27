use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use cat_core::{CatWorld, GlobalInput, MouseButton, tr, tr_format};
use cat_render::{CatRenderer, DotStyle, SkinSource};
use crossbeam_channel::{Receiver, Sender, unbounded};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use serde::Deserialize;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
};
use tracing::{debug, info, warn};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    backend::WaylandError,
    globals::registry_queue_init,
    protocol::{wl_output, wl_surface},
};

use crate::config::{AppConfig, activate_skin};
use crate::platform::mouse::{self, Buttons, NOTCH};
use crate::tray::{TrayCommand, TrayController};

#[derive(Debug, Clone, Deserialize)]
struct HyprMonitor {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default = "default_one")]
    scale: f32,
    #[serde(default)]
    focused: bool,
}

const fn default_one() -> f32 {
    1.0
}

struct HyprlandIpc {
    socket_path: PathBuf,
    monitors: Vec<HyprMonitor>,
    last_monitor_refresh: Instant,
}

impl HyprlandIpc {
    fn from_env() -> Result<Self, String> {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").map_err(|_| {
            tr!(
                "未设置 XDG_RUNTIME_DIR 环境变量",
                "環境変数 XDG_RUNTIME_DIR が設定されていません",
                "XDG_RUNTIME_DIR is not set"
            )
            .to_owned()
        })?;
        let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").map_err(|_| {
            tr!(
                "未检测到 HYPRLAND_INSTANCE_SIGNATURE，当前会话可能不是 Hyprland",
                "HYPRLAND_INSTANCE_SIGNATURE が見つかりません。Hyprland セッションで実行しているか確認してください",
                "HYPRLAND_INSTANCE_SIGNATURE is missing. Check that Hyprland is running",
            ).to_owned()
        })?;
        let socket_path = PathBuf::from(runtime_dir)
            .join("hypr")
            .join(sig)
            .join(".socket.sock");
        if !socket_path.exists() {
            return Err(tr_format!(
                "未找到 Hyprland Socket: {}",
                "Hyprland のソケットが見つかりません: {}",
                "Hyprland socket not found: {}",
                socket_path.display()
            ));
        }
        let mut ipc = Self {
            socket_path,
            monitors: Vec::new(),
            last_monitor_refresh: Instant::now() - Duration::from_secs(10),
        };
        ipc.refresh_monitors();
        Ok(ipc)
    }

    /// Hyprland socket1 采用短连接请求-响应模式，每次独立连接避免状态滞后或坐标漂移
    fn query(&self, command: &str) -> Result<String, String> {
        let mut stream = UnixStream::connect(&self.socket_path).map_err(|e| {
            tr_format!(
                "连接 Hyprland Socket 失败: {e}",
                "Hyprland のソケットに接続できませんでした: {e}",
                "Could not connect to the Hyprland socket: {e}"
            )
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(80)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(80)));
        stream.write_all(command.as_bytes()).map_err(|e| {
            tr_format!(
                "发送 Hyprland 命令失败: {e}",
                "Hyprland にコマンドを送信できませんでした: {e}",
                "Could not send the Hyprland command: {e}"
            )
        })?;
        let mut resp = String::new();
        stream.read_to_string(&mut resp).map_err(|e| {
            tr_format!(
                "读取 Hyprland 响应失败: {e}",
                "Hyprland の応答を読み取れませんでした: {e}",
                "Could not read the Hyprland response: {e}"
            )
        })?;
        Ok(resp)
    }

    fn refresh_monitors(&mut self) {
        self.last_monitor_refresh = Instant::now();
        match self.query("j/monitors") {
            Ok(json) => match serde_json::from_str::<Vec<HyprMonitor>>(&json) {
                Ok(mons) => {
                    debug!(
                        count = mons.len(),
                        "{}",
                        tr!(
                            "已刷新 Hyprland 显示器拓扑",
                            "Hyprland のモニター配置を更新しました",
                            "Updated the Hyprland monitor layout"
                        )
                    );
                    self.monitors = mons;
                }
                Err(err) => {
                    warn!(%err, "{}", tr!(
                        "解析 j/monitors JSON 失败",
                        "j/monitors の JSON を解析できませんでした",
                        "Could not parse the JSON from j/monitors",
                    ))
                }
            },
            Err(err) => {
                warn!(%err, "{}", tr!(
                    "查询 j/monitors 失败",
                    "j/monitors の取得に失敗しました",
                    "The j/monitors query failed",
                ))
            }
        }
    }

    /// 查询精确全局光标逻辑坐标，并减去当前覆盖层所在显示器的 (x, y) 偏移量
    fn query_local_cursor(&mut self, output_offset: Option<(i32, i32)>) -> Option<(f32, f32)> {
        if self.last_monitor_refresh.elapsed() >= Duration::from_secs(2) {
            self.refresh_monitors();
        }
        let raw = self.query("cursorpos").ok()?;
        let (gx, gy) = parse_cursorpos(&raw)?;

        let (ox, oy) = if let Some(offset) = output_offset {
            offset
        } else {
            self.active_monitor_offset(gx, gy)
        };
        Some((gx - ox as f32, gy - oy as f32))
    }

    fn active_monitor_offset(&self, gx: f32, gy: f32) -> (i32, i32) {
        if let Some(m) = self.monitors.iter().find(|m| {
            let scale = m.scale.max(0.5);
            let lw = m.width as f32 / scale;
            let lh = m.height as f32 / scale;
            gx >= m.x as f32 && gx < m.x as f32 + lw && gy >= m.y as f32 && gy < m.y as f32 + lh
        }) {
            return (m.x, m.y);
        }
        if let Some(m) = self.monitors.iter().find(|m| m.focused) {
            return (m.x, m.y);
        }
        self.monitors.first().map(|m| (m.x, m.y)).unwrap_or((0, 0))
    }
}

fn parse_cursorpos(raw: &str) -> Option<(f32, f32)> {
    let mut parts = raw.trim().split(',');
    let x = parts.next()?.trim().parse::<f32>().ok()?;
    let y = parts.next()?.trim().parse::<f32>().ok()?;
    Some((x, y))
}

#[derive(Default)]
struct EvdevPointer {
    buttons: Buttons,
    ctrl: [bool; 2],
}

impl EvdevPointer {
    fn input(
        &mut self,
        ev: evdev::InputEvent,
        keyboard_ctrl: impl FnOnce() -> bool,
    ) -> Option<GlobalInput> {
        use evdev::{EventSummary, KeyCode, RelativeAxisCode};
        let ctrl = || self.ctrl[0] || self.ctrl[1] || keyboard_ctrl();
        match ev.destructure() {
            EventSummary::Key(_, code @ (KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL), v) => {
                // 键鼠共用一个设备时，按事件顺序处理 Ctrl。
                self.ctrl[usize::from(code == KeyCode::KEY_RIGHTCTRL)] = v != 0;
                None
            }
            EventSummary::Key(_, code, value @ (0 | 1)) => {
                let button = match code {
                    KeyCode::BTN_LEFT => MouseButton::Left,
                    KeyCode::BTN_RIGHT => MouseButton::Right,
                    KeyCode::BTN_MIDDLE => MouseButton::Middle,
                    _ => return None,
                };
                let pressed = value == 1;
                let ctrl = pressed && button == MouseButton::Left && ctrl();
                Some(self.buttons.event(button, pressed, ctrl))
            }
            EventSummary::RelativeAxis(_, RelativeAxisCode::REL_WHEEL, value) => {
                mouse::wheel(0.0, value as f32 * NOTCH, ctrl())
            }
            EventSummary::RelativeAxis(_, RelativeAxisCode::REL_HWHEEL, value) => {
                mouse::wheel(value as f32 * NOTCH, 0.0, ctrl())
            }
            _ => None,
        }
    }
}

/// 后台 evdev 线程：监听所有支持 BTN_LEFT 的指针设备；若无 /dev/input 权限则优雅降级不 panic
fn spawn_evdev_listener(tx: Sender<GlobalInput>, stop_flag: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("cat-evdev".into())
        .spawn(move || {
            let mut devices = Vec::new();
            let mut keyboards = Vec::new();
            let mut perm_denied = false;

            for (_path, dev) in evdev::enumerate() {
                if dev
                    .supported_keys()
                    .is_some_and(|keys| keys.contains(evdev::KeyCode::BTN_LEFT))
                {
                    if let Err(err) = dev.set_nonblocking(true) {
                        debug!(%err, "{}", tr!(
                            "设置 evdev 非阻塞失败",
                            "evdev にノンブロッキングモードを設定できませんでした",
                            "Could not set evdev to nonblocking mode",
                        ));
                    }
                    devices.push((dev, EvdevPointer::default()));
                } else if dev.supported_keys().is_some_and(|keys| {
                    keys.contains(evdev::KeyCode::KEY_LEFTCTRL)
                        || keys.contains(evdev::KeyCode::KEY_RIGHTCTRL)
                }) {
                    keyboards.push(dev);
                }
            }

            if devices.is_empty() {
                if let Ok(entries) = std::fs::read_dir("/dev/input") {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| n.starts_with("event"))
                            && let Err(e) = std::fs::File::open(&p)
                            && e.kind() == std::io::ErrorKind::PermissionDenied
                        {
                            perm_denied = true;
                            break;
                        }
                    }
                }
                if perm_denied {
                    warn!("{}", tr!(
                        "无 /dev/input 读取权限，目前仅跟随光标，不响应点击或滚轮。\
                         如需完整交互，请执行 sudo usermod -aG input $USER 并重新登录。",
                        "/dev/input の読み取り権限がないため、カーソル位置のみを追跡します。\
                         クリックとスクロールを有効にするには sudo usermod -aG input $USER を実行し、再ログインしてください。",
                        "No read access to /dev/input. Only cursor movement is available. \
                         To enable clicks and scrolling, run sudo usermod -aG input $USER and log in again.",
                    ));
                } else {
                    warn!("{}", tr!(
                        "未检测到支持 BTN_LEFT 的 evdev 输入设备，已降级为仅坐标追踪。",
                        "BTN_LEFT に対応する evdev デバイスが見つかりません。カーソル位置のみを追跡します。",
                        "No evdev device supports BTN_LEFT. Tracking cursor position only.",
                    ));
                }
                return;
            }

            info!(
                device_count = devices.len(),
                "{}", tr!(
                    "evdev 全局点击/滚轮监听已启动",
                    "evdev でマウスクリックとスクロールの監視を開始しました",
                    "Started listening for global clicks and scrolls via evdev",
                )
            );

            // 独立键盘只在左键按下或滚动时查询 Ctrl 是否按住，不读取键盘事件流。
            let keyboard_ctrl = || {
                keyboards.iter().any(|dev| {
                    dev.get_key_state().is_ok_and(|keys| {
                        keys.contains(evdev::KeyCode::KEY_LEFTCTRL)
                            || keys.contains(evdev::KeyCode::KEY_RIGHTCTRL)
                    })
                })
            };
            while !stop_flag.load(Ordering::Relaxed) {
                let mut had_event = false;
                for (dev, pointer) in &mut devices {
                    match dev.fetch_events() {
                        Ok(events) => {
                            for ev in events {
                                had_event = true;
                                if let Some(input) = pointer.input(ev, keyboard_ctrl) {
                                    let _ = tx.send(input);
                                }
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(err) => {
                            debug!(%err, "{}", tr!(
                                "evdev 读取异常",
                                "evdev の入力を読み取れませんでした",
                                "Could not read evdev events",
                            ));
                        }
                    }
                }
                if !had_event {
                    std::thread::sleep(Duration::from_millis(6));
                }
            }
        })
        .ok();
}

struct HyprOverlayApp {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor_state: CompositorState,
    layer: LayerSurface,
    width: u32,
    height: u32,
    scale_factor: i32,
    configured: bool,
    exit: bool,
    output: Option<wl_output::WlOutput>,
    output_offset: Option<(i32, i32)>,
}

impl CompositorHandler for HyprOverlayApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.scale_factor = new_factor.max(1);
        surface.set_buffer_scale(self.scale_factor);
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        self.output = Some(output.clone());
        if let Some(info) = self.output_state.info(output) {
            self.output_offset = info.logical_position;
            self.scale_factor = info.scale_factor.max(1);
            surface.set_buffer_scale(self.scale_factor);
            info!(
                output = ?info.name,
                logical_pos = ?info.logical_position,
                scale = info.scale_factor,
                "{}", tr!(
                    "覆盖层进入 Wayland 显示器",
                    "オーバーレイが Wayland の出力に移動しました",
                    "Overlay entered a Wayland output",
                )
            );
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if self.output.as_ref() == Some(output) {
            self.output = None;
            self.output_offset = None;
        }
    }
}

impl OutputHandler for HyprOverlayApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.output.as_ref() == Some(&output)
            && let Some(info) = self.output_state.info(&output)
        {
            self.output_offset = info.logical_position;
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for HyprOverlayApp {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if configure.new_size.0 > 0 {
            self.width = configure.new_size.0;
        }
        if configure.new_size.1 > 0 {
            self.height = configure.new_size.1;
        }
        self.configured = true;
    }
}

impl ProvidesRegistryState for HyprOverlayApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_compositor!(HyprOverlayApp);
delegate_output!(HyprOverlayApp);
delegate_layer!(HyprOverlayApp);
delegate_registry!(HyprOverlayApp);

pub fn run(mut config: AppConfig, mut config_path: Option<PathBuf>) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| {
        tr_format!(
            "无法连接到 Wayland 合成器（请确认在 Hyprland/Wayland 会话下运行）: {e}",
            "Wayland コンポジターに接続できません。Hyprland/Wayland セッションで実行しているか確認してください: {e}",
            "Could not connect to the Wayland compositor. Check that a Hyprland/Wayland session is running: {e}",
        )
    })?;
    let (globals, mut event_queue) = registry_queue_init::<HyprOverlayApp>(&conn).map_err(|e| {
        tr_format!(
            "初始化 Wayland Registry 失败: {e}",
            "Wayland レジストリを初期化できませんでした: {e}",
            "Could not initialize the Wayland registry: {e}"
        )
    })?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh).map_err(|e| {
        tr_format!(
            "绑定 wl_compositor 失败: {e}",
            "wl_compositor にバインドできませんでした: {e}",
            "Could not bind wl_compositor: {e}"
        )
    })?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| {
        tr_format!(
            "绑定 zwlr_layer_shell_v1 失败（Hyprland 必需）: {e}",
            "Hyprland に必要な zwlr_layer_shell_v1 にバインドできませんでした: {e}",
            "Could not bind zwlr_layer_shell_v1, which Hyprland requires: {e}"
        )
    })?;
    let output_state = OutputState::new(&globals, &qh);
    let registry_state = RegistryState::new(&globals);

    let wl_surface = compositor_state.create_surface(&qh);
    // 关键：绑定空 wl_region 实现 100% 鼠标穿透，绝不拦截任何底层窗口点击
    let empty_region = Region::new(&compositor_state).map_err(|e| {
        tr_format!(
            "创建空 wl_region 失败: {e}",
            "空の wl_region を作成できませんでした: {e}",
            "Could not create an empty wl_region: {e}"
        )
    })?;
    wl_surface.set_input_region(Some(empty_region.wl_region()));

    let layer = layer_shell.create_layer_surface(
        &qh,
        wl_surface,
        Layer::Overlay,
        Some("cat-cursor-overlay"),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(0, 0);
    layer.commit();

    let mut app = HyprOverlayApp {
        registry_state,
        output_state,
        compositor_state,
        layer,
        width: 1920,
        height: 1080,
        scale_factor: 1,
        configured: false,
        exit: false,
        output: None,
        output_offset: None,
    };

    // 等待首次 layer-shell configure 获取显示器实际逻辑尺寸
    while !app.configured && !app.exit {
        event_queue.blocking_dispatch(&mut app).map_err(|e| {
            tr_format!(
                "Wayland 初始调度失败: {e}",
                "Wayland の初回イベント処理に失敗しました: {e}",
                "Initial Wayland event dispatch failed: {e}"
            )
        })?;
    }
    if app.exit {
        return Ok(());
    }

    // 再次提交空输入区域确保在 configure 后仍严格穿透
    if let Ok(empty) = Region::new(&app.compositor_state) {
        app.layer
            .wl_surface()
            .set_input_region(Some(empty.wl_region()));
    }
    app.layer
        .wl_surface()
        .set_buffer_scale(app.scale_factor.max(1));

    // 通过 raw-window-handle 将 wl_display + wl_surface 交给 wgpu 创建透明渲染表面
    let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
        NonNull::new(conn.backend().display_ptr() as *mut _).ok_or_else(|| {
            tr!(
                "Wayland display 指针为空",
                "Wayland の display ポインターが null です",
                "The Wayland display pointer is null"
            )
            .to_owned()
        })?,
    ));
    let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
        NonNull::new(app.layer.wl_surface().id().as_ptr() as *mut _).ok_or_else(|| {
            tr!(
                "Wayland surface 指针为空",
                "Wayland の surface ポインターが null です",
                "The Wayland surface pointer is null"
            )
            .to_owned()
        })?,
    ));

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
        ..Default::default()
    });
    let surface = unsafe {
        instance
            .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle,
                raw_window_handle,
            })
            .map_err(|e| {
                tr_format!(
                    "创建 Wayland wgpu 表面失败: {e}",
                    "Wayland 用の wgpu サーフェスを作成できませんでした: {e}",
                    "Could not create the Wayland wgpu surface: {e}"
                )
            })?
    };

    let mut world = CatWorld::new(config.to_physics_params());
    world.show_cat = config.display.show_cat;
    world.dot_mode = config.resolved_dot_mode();
    let skin = config.load_skin(&mut world, config_path.as_deref());
    config.apply_follow(&mut world);
    let phys_w = app.width.saturating_mul(app.scale_factor as u32).max(1);
    let phys_h = app.height.saturating_mul(app.scale_factor as u32).max(1);
    let mut renderer = CatRenderer::new(
        &instance,
        surface,
        phys_w,
        phys_h,
        app.scale_factor as f32,
        skin,
    )?;

    let mut dot_style: DotStyle = config.to_dot_style();

    let mut hypr_ipc = match HyprlandIpc::from_env() {
        Ok(ipc) => {
            info!(
                "{}",
                tr!(
                    "已连接 Hyprland IPC，启用精确 cursorpos 光标同步",
                    "Hyprland IPC に接続し、cursorpos によるカーソル追跡を有効にしました",
                    "Connected to Hyprland IPC and enabled cursor tracking with cursorpos"
                )
            );
            Some(ipc)
        }
        Err(err) => {
            warn!(%err, "{}", tr!(
                "Hyprland IPC 不可用，无法获取实时光标坐标",
                "Hyprland IPC が利用できないため、現在のカーソル位置を取得できません",
                "Hyprland IPC is unavailable. Cannot read the current cursor position",
            ));
            None
        }
    };

    let (ev_tx, ev_rx): (Sender<GlobalInput>, Receiver<GlobalInput>) = unbounded();
    let stop_flag = Arc::new(AtomicBool::new(false));
    spawn_evdev_listener(ev_tx, Arc::clone(&stop_flag));

    let mut tray =
        TrayController::try_new(world.coat, world.dot_mode, world.params.cat_scale, &config);
    let mut last_tick = Instant::now();
    let mut last_size = (phys_w, phys_h, app.scale_factor);
    let mut last_cursor: Option<(f32, f32)> = None;
    let mut pointer_activity = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);

    info!(
        "{}",
        tr!(
            "Custom Cursor Hyprland 覆盖层已启动（Ctrl+C 或托盘退出）",
            "Custom Cursor の Hyprland オーバーレイを起動しました（Ctrl+C またはトレイから終了）",
            "Started the Custom Cursor Hyprland overlay. Press Ctrl+C or use the tray menu to quit"
        )
    );

    while !app.exit {
        let frame_start = Instant::now();
        // dispatch_pending 只分派已读取的事件。非阻塞读取可及时响应显示器尺寸和缩放变化。
        if let Some(guard) = event_queue.prepare_read()
            && let Err(err) = guard.read()
            && !matches!(&err, WaylandError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock)
        {
            warn!(%err, "{}", tr!(
                "读取 Wayland 事件失败",
                "Wayland イベントを読み取れませんでした",
                "Could not read Wayland events",
            ));
            break;
        }
        if let Err(err) = event_queue.dispatch_pending(&mut app) {
            warn!(%err, "{}", tr!(
                "分派 Wayland 事件失败",
                "Wayland イベントを処理できませんでした",
                "Could not dispatch Wayland events",
            ));
            break;
        }
        let _ = conn.flush();

        world.set_bounds(app.width as f32, app.height as f32);
        if let Some(ipc) = hypr_ipc.as_mut()
            && let Some((x, y)) = ipc.query_local_cursor(app.output_offset)
        {
            world.push_input(GlobalInput::PointerMove { x, y });
        }
        while let Ok(input) = ev_rx.try_recv() {
            world.push_input(input);
        }

        // 处理托盘菜单事件
        for cmd in tray.poll_commands(&config, &mut config_path, &mut world) {
            match cmd {
                TrayCommand::ToggleCat => {
                    world.show_cat = !world.show_cat;
                    tray.set_visible(world.show_cat);
                }
                TrayCommand::Preview(input) => world.push_input(input),
                TrayCommand::SetLanguage(language) => {
                    config.set_language(language, &mut config_path);
                    tray.set_active_language(language, world.params.cat_scale);
                    tray.sync_skin(&config);
                }
                TrayCommand::SetScale(scale) => {
                    let active = config.set_scale(scale, &mut config_path);
                    world.set_scale(active);
                    tray.set_active_scale(active);
                }
                TrayCommand::SetDotMode(mode) => {
                    world.dot_mode = mode;
                    tray.set_active_dot_mode(mode);
                    info!(
                        ?mode,
                        "{}",
                        tr!(
                            "切换定位圆点模式",
                            "カーソルマーカーの表示方法を変更しました",
                            "Changed the cursor marker mode"
                        )
                    );
                }
                TrayCommand::SetCoat(coat) => {
                    renderer.reload_skin(activate_skin(
                        &mut world,
                        coat,
                        SkinSource::ProceduralVector,
                    ));
                    config.apply_follow(&mut world);
                    tray.use_temporary_coat(&mut config, coat);
                    info!(
                        coat = coat.id(),
                        "{}",
                        tr!(
                            "切换猫咪皮肤",
                            "猫の種類を変更しました",
                            "Changed the cat’s coat"
                        )
                    );
                }
                TrayCommand::ReloadConfig => {
                    let (reloaded, path) = AppConfig::load(config_path.as_deref());
                    config_path = path;
                    config = reloaded;
                    world.params = config.to_physics_params();
                    world.set_scale(world.params.cat_scale);
                    world.show_cat = config.display.show_cat;
                    world.dot_mode = config.resolved_dot_mode();
                    dot_style = config.to_dot_style();
                    renderer.reload_skin(config.load_skin(&mut world, config_path.as_deref()));
                    config.apply_follow(&mut world);
                    tray.set_visible(world.show_cat);
                    tray.set_active_coat(world.coat);
                    tray.set_active_dot_mode(world.dot_mode);
                    tray.set_active_language(config.display.language, world.params.cat_scale);
                    tray.sync_skin(&config);
                }
                TrayCommand::Quit => app.exit = true,
            }
        }
        if app.exit {
            break;
        }

        // 检查尺寸/缩放变化
        let cur_phys_w = app.width.saturating_mul(app.scale_factor as u32).max(1);
        let cur_phys_h = app.height.saturating_mul(app.scale_factor as u32).max(1);
        if (cur_phys_w, cur_phys_h, app.scale_factor) != last_size {
            last_size = (cur_phys_w, cur_phys_h, app.scale_factor);
            renderer.resize(cur_phys_w, cur_phys_h, app.scale_factor as f32);
        }

        let now = Instant::now();
        let dt = (now - last_tick).as_secs_f32();
        last_tick = now;
        world.step(dt);

        let snap = world.snapshot();
        if snap.has_cursor {
            if last_cursor != Some(snap.cursor_pos) {
                if last_cursor.is_some() {
                    pointer_activity = Instant::now();
                }
                last_cursor = Some(snap.cursor_pos);
            }
        } else {
            last_cursor = None;
        }
        let pointer_active = pointer_activity.elapsed() < Duration::from_millis(500);
        match renderer.render(&snap, &dot_style, config.cat.scale) {
            Ok(()) => {}
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                renderer.resize(cur_phys_w, cur_phys_h, app.scale_factor as f32);
            }
            Err(wgpu::SurfaceError::Timeout) => {}
            Err(err) => {
                warn!(%err, "{}", tr!(
                    "渲染帧出错",
                    "フレームを描画できませんでした",
                    "Could not render the frame",
                ))
            }
        }

        let fps = config.display.target_fps(&snap, pointer_active);
        let target_frame = Duration::from_secs_f64(1.0 / fps as f64);
        if let Some(remain) = target_frame.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(remain);
        }
    }

    stop_flag.store(true, Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evdev_ignores_repeats_and_maps_horizontal_scrolling() {
        use evdev::{KeyCode, KeyEvent, RelativeAxisCode, RelativeAxisEvent};
        let mut pointer = EvdevPointer::default();
        let key = |code, v| KeyEvent::new(code, v).into();
        let wheel = RelativeAxisEvent::new(RelativeAxisCode::REL_HWHEEL, -1);
        assert_eq!(pointer.input(key(KeyCode::BTN_EXTRA, 1), || false), None);
        assert_eq!(pointer.input(key(KeyCode::KEY_LEFTCTRL, 1), || false), None);
        assert_eq!(pointer.input(wheel.into(), || false), None);
        assert_eq!(
            pointer.input(key(KeyCode::BTN_LEFT, 1), || false),
            Some(GlobalInput::MouseDown(MouseButton::Right))
        );
        assert_eq!(pointer.input(key(KeyCode::BTN_LEFT, 2), || false), None);
        assert_eq!(pointer.input(key(KeyCode::KEY_LEFTCTRL, 0), || false), None);
        assert_eq!(
            pointer.input(key(KeyCode::BTN_LEFT, 0), || false),
            Some(GlobalInput::MouseUp(MouseButton::Right))
        );
        assert_eq!(
            pointer.input(wheel.into(), || false),
            Some(GlobalInput::Scroll {
                delta_x: -NOTCH,
                delta_y: 0.0
            })
        );
    }

    #[test]
    fn separate_keyboard_only_queried_for_ctrl_sensitive_events() {
        use evdev::{KeyCode, KeyEvent, RelativeAxisCode, RelativeAxisEvent};
        let mut pointer = EvdevPointer::default();
        let left = |v| KeyEvent::new(KeyCode::BTN_LEFT, v).into();
        assert_eq!(
            pointer.input(left(1), || true),
            Some(GlobalInput::MouseDown(MouseButton::Right))
        );
        assert_eq!(
            pointer.input(left(0), || unreachable!()),
            Some(GlobalInput::MouseUp(MouseButton::Right))
        );
        let wheel = RelativeAxisEvent::new(RelativeAxisCode::REL_WHEEL, 1);
        assert_eq!(pointer.input(wheel.into(), || true), None);
        let motion = RelativeAxisEvent::new(RelativeAxisCode::REL_X, 1);
        assert_eq!(pointer.input(motion.into(), || unreachable!()), None);
    }

    #[test]
    fn parses_hyprland_cursorpos_response() {
        assert_eq!(parse_cursorpos("1280, 720\n"), Some((1280.0, 720.0)));
        assert_eq!(parse_cursorpos(" -120, 45 "), Some((-120.0, 45.0)));
        assert_eq!(parse_cursorpos("invalid"), None);
    }
}
