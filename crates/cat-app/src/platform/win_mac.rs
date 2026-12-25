use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cat_core::{CatWorld, GlobalInput};
use cat_render::{CatRenderer, DotStyle, SkinSource};
use crossbeam_channel::{Receiver, Sender, unbounded};
use tracing::{info, warn};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowAttributes, WindowId, WindowLevel},
};

use crate::config::AppConfig;
use crate::tray::{TrayCommand, TrayController};

struct WinMacApp {
    config: AppConfig,
    config_path: Option<PathBuf>,
    world: CatWorld,
    dot_style: DotStyle,
    input_tx: Sender<GlobalInput>,
    input_rx: Receiver<GlobalInput>,

    window: Option<Arc<Window>>,
    renderer: Option<CatRenderer<'static>>,
    tray: Option<TrayController>,
    window_origin_logical: (f32, f32),
    scale_factor: f32,
    last_tick: Instant,

    #[cfg(target_os = "macos")]
    _mac_monitor: Option<macos_native::GlobalMouseMonitor>,
}

impl WinMacApp {
    fn new(config: AppConfig, config_path: Option<PathBuf>) -> Self {
        let (input_tx, input_rx) = unbounded();
        let mut world = CatWorld::new(config.to_physics_params());
        world.show_cat = config.display.show_cat;
        world.dot_mode = config.resolved_dot_mode();
        world.coat = config.resolved_coat();
        let dot_style = config.to_dot_style();
        Self {
            config,
            config_path,
            world,
            dot_style,
            input_tx,
            input_rx,
            window: None,
            renderer: None,
            tray: None,
            window_origin_logical: (0.0, 0.0),
            scale_factor: 1.0,
            last_tick: Instant::now(),
            #[cfg(target_os = "macos")]
            _mac_monitor: None,
        }
    }

    fn reload_config(&mut self) {
        let (reloaded, _) = AppConfig::load(self.config_path.as_deref());
        self.config = reloaded;
        self.world.params = self.config.to_physics_params();
        self.world.show_cat = self.config.display.show_cat;
        self.world.dot_mode = self.config.resolved_dot_mode();
        self.world.coat = self.config.resolved_coat();
        self.dot_style = self.config.to_dot_style();
        if let Some(renderer) = self.renderer.as_mut() {
            let base_dir = self.config_path.as_deref().and_then(Path::parent);
            renderer.reload_skin(self.config.load_skin(base_dir));
        }
        if let Some(tray) = self.tray.as_ref() {
            tray.set_active_coat(self.world.coat);
            tray.set_active_dot_mode(self.world.dot_mode);
        }
    }

    fn poll_platform_cursor(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some((gx, gy)) = macos_native::query_cursor_top_left_logical() {
            self.world.push_input(GlobalInput::PointerMove {
                x: gx - self.window_origin_logical.0,
                y: gy - self.window_origin_logical.1,
            });
        }

        #[cfg(target_os = "windows")]
        if let Some((px, py)) = windows_native::query_cursor_physical() {
            let lx = px as f32 / self.scale_factor - self.window_origin_logical.0;
            let ly = py as f32 / self.scale_factor - self.window_origin_logical.1;
            self.world
                .push_input(GlobalInput::PointerMove { x: lx, y: ly });
        }
    }
}

impl ApplicationHandler for WinMacApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next());
        let (pos, size, _scale) = match monitor {
            Some(m) => (m.position(), m.size(), m.scale_factor() as f32),
            None => (PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080), 1.0),
        };

        #[allow(unused_mut)]
        let mut attrs = WindowAttributes::default()
            .with_title("cat-cursor")
            .with_transparent(true)
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_position(pos)
            .with_inner_size(size)
            .with_active(false);

        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs = attrs.with_has_shadow(false);
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                warn!(%err, "创建透明悬浮窗口失败");
                event_loop.exit();
                return;
            }
        };

        if let Err(err) = window.set_cursor_hittest(false) {
            warn!(%err, "set_cursor_hittest(false) 调用失败");
        }

        self.scale_factor = window.scale_factor() as f32;
        let inner_pos = window.inner_position().unwrap_or(pos);
        self.window_origin_logical = (
            inner_pos.x as f32 / self.scale_factor,
            inner_pos.y as f32 / self.scale_factor,
        );

        #[cfg(target_os = "windows")]
        windows_native::configure_overlay_window(&window);

        #[cfg(target_os = "macos")]
        {
            macos_native::configure_overlay_window(&window);
            self._mac_monitor = Some(macos_native::GlobalMouseMonitor::install(
                self.input_tx.clone(),
            ));
        }

        #[cfg(target_os = "windows")]
        windows_native::spawn_rdev_listener(
            self.input_tx.clone(),
            self.scale_factor,
            self.window_origin_logical,
        );

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = match instance.create_surface(Arc::clone(&window)) {
            Ok(s) => s,
            Err(err) => {
                warn!(%err, "创建 wgpu 表面失败");
                event_loop.exit();
                return;
            }
        };

        let base_dir = self.config_path.as_deref().and_then(Path::parent);
        let skin = self.config.load_skin(base_dir);
        let inner = window.inner_size();
        match CatRenderer::new(
            &instance,
            surface,
            inner.width.max(1),
            inner.height.max(1),
            self.scale_factor,
            skin,
        ) {
            Ok(renderer) => self.renderer = Some(renderer),
            Err(err) => {
                warn!(%err, "初始化渲染器失败");
                event_loop.exit();
                return;
            }
        }

        self.tray = Some(TrayController::try_new(self.world.coat, self.world.dot_mode));
        self.window = Some(window);
        self.last_tick = Instant::now();
        info!(
            width = inner.width,
            height = inner.height,
            scale = self.scale_factor,
            "cat-cursor 透明置顶穿透窗口已启动"
        );
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Moved(new_pos) => {
                self.window_origin_logical = (
                    new_pos.x as f32 / self.scale_factor,
                    new_pos.y as f32 / self.scale_factor,
                );
            }
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(new_size.width, new_size.height, self.scale_factor);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor as f32;
                if let (Some(win), Some(renderer)) = (self.window.as_ref(), self.renderer.as_mut()) {
                    let s = win.inner_size();
                    renderer.resize(s.width, s.height, self.scale_factor);
                }
            }
            WindowEvent::RedrawRequested => {
                let cmds = self
                    .tray
                    .as_ref()
                    .map(|t| t.poll_commands())
                    .unwrap_or_default();
                for cmd in cmds {
                    match cmd {
                        TrayCommand::ToggleCat => self.world.show_cat = !self.world.show_cat,
                        TrayCommand::SetDotMode(mode) => {
                            self.world.dot_mode = mode;
                            if let Some(tray) = self.tray.as_ref() {
                                tray.set_active_dot_mode(mode);
                            }
                            info!(?mode, "切换定位圆点模式");
                        }
                        TrayCommand::SetCoat(coat) => {
                            self.world.coat = coat;
                            if let Some(renderer) = self.renderer.as_mut() {
                                renderer.reload_skin(SkinSource::ProceduralVector);
                            }
                            if let Some(tray) = self.tray.as_ref() {
                                tray.set_active_coat(coat);
                            }
                            info!(coat = coat.id(), "切换猫咪皮肤");
                        }
                        TrayCommand::ReloadConfig => self.reload_config(),
                        TrayCommand::Quit => {
                            event_loop.exit();
                            return;
                        }
                    }
                }

                self.poll_platform_cursor();
                while let Ok(ev) = self.input_rx.try_recv() {
                    self.world.push_input(ev);
                }

                let now = Instant::now();
                let dt = (now - self.last_tick).as_secs_f32();
                self.last_tick = now;
                self.world.step(dt);

                let snap = self.world.snapshot();
                if let Some(renderer) = self.renderer.as_mut() {
                    match renderer.render(&snap, &self.dot_style, self.config.cat.scale) {
                        Ok(()) => {}
                        Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            if let Some(win) = self.window.as_ref() {
                                let s = win.inner_size();
                                renderer.resize(s.width, s.height, self.scale_factor);
                            }
                        }
                        Err(wgpu::SurfaceError::Timeout) => {}
                        Err(err) => warn!(%err, "渲染帧异常"),
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(win) = self.window.as_ref() {
            win.request_redraw();
        }
        let fps = self.config.display.fps_limit.clamp(15, 240) as f64;
        let next = Instant::now() + Duration::from_secs_f64(1.0 / fps);
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
    }
}

pub fn run(config: AppConfig, config_path: Option<PathBuf>) -> Result<(), String> {
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory);
    }
    let event_loop = builder
        .build()
        .map_err(|e| format!("创建事件循环失败: {e}"))?;
    let mut app = WinMacApp::new(config, config_path);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("运行事件循环失败: {e}"))
}

#[cfg(target_os = "windows")]
mod windows_native {
    use cat_core::{GlobalInput, MouseButton};
    use crossbeam_channel::Sender;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tracing::{info, warn};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        },
    };
    use winit::window::Window;

    /// 设置 WS_EX_TOOLWINDOW（隐藏任务栏和 Alt-Tab）与 WS_EX_TRANSPARENT | WS_EX_LAYERED（穿透）
    pub fn configure_overlay_window(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as HWND;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = ex
                | (WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE) as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        info!("Windows 扩展样式已设置（WS_EX_TOOLWINDOW + 置顶穿透）");
    }

    pub fn query_cursor_physical() -> Option<(i32, i32)> {
        let mut pt = POINT { x: 0, y: 0 };
        let ok = unsafe { GetCursorPos(&mut pt) };
        if ok != 0 { Some((pt.x, pt.y)) } else { None }
    }

    pub fn spawn_rdev_listener(
        tx: Sender<GlobalInput>,
        scale_factor: f32,
        origin_logical: (f32, f32),
    ) {
        std::thread::Builder::new()
            .name("cat-rdev-win".into())
            .spawn(move || {
                let res = rdev::listen(move |event| match event.event_type {
                    rdev::EventType::MouseMove { x, y } => {
                        let _ = tx.send(GlobalInput::PointerMove {
                            x: x as f32 / scale_factor - origin_logical.0,
                            y: y as f32 / scale_factor - origin_logical.1,
                        });
                    }
                    rdev::EventType::ButtonPress(b) => {
                        if let Some(btn) = map_button(b) {
                            let _ = tx.send(GlobalInput::MouseDown(btn));
                        }
                    }
                    rdev::EventType::ButtonRelease(b) => {
                        if let Some(btn) = map_button(b) {
                            let _ = tx.send(GlobalInput::MouseUp(btn));
                        }
                    }
                    rdev::EventType::Wheel { delta_x, delta_y } => {
                        let _ = tx.send(GlobalInput::Scroll {
                            delta_x: delta_x as f32,
                            delta_y: delta_y as f32,
                        });
                    }
                    _ => {}
                });
                if let Err(err) = res {
                    warn!(?err, "rdev::listen 退出，已保留 GetCursorPos 光标同步");
                }
            })
            .ok();
    }

    fn map_button(b: rdev::Button) -> Option<MouseButton> {
        match b {
            rdev::Button::Left => Some(MouseButton::Left),
            rdev::Button::Right => Some(MouseButton::Right),
            rdev::Button::Middle => Some(MouseButton::Middle),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_native {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use cat_core::{GlobalInput, MouseButton};
    use crossbeam_channel::Sender;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSColor, NSEvent, NSEventMask, NSEventType, NSScreen, NSView,
        NSWindowCollectionBehavior,
    };
    use objc2_foundation::MainThreadMarker;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tracing::info;
    use winit::window::Window;

    /// 配置 macOS NSWindow 跨所有 Space 与全屏应用置顶、完全透明、忽略鼠标事件
    pub fn configure_overlay_window(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return;
        };
        unsafe {
            let ns_view: &NSView = &*(appkit.ns_view.as_ptr() as *const NSView);
            if let Some(ns_window) = ns_view.window() {
                ns_window.setOpaque(false);
                ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
                ns_window.setHasShadow(false);
                ns_window.setIgnoresMouseEvents(true);
                // ScreenSaverWindowLevel (1000) 确保悬浮在菜单栏与全屏应用之上
                ns_window.setLevel(1000);
                ns_window.setCollectionBehavior(
                    NSWindowCollectionBehavior::CanJoinAllSpaces
                        | NSWindowCollectionBehavior::FullScreenAuxiliary
                        | NSWindowCollectionBehavior::Stationary
                        | NSWindowCollectionBehavior::IgnoresCycle,
                );
                info!("macOS NSWindow 已启用跨 Space / 全屏置顶与完全鼠标穿透");
            }
        }
    }

    /// 通过 AppKit NSEvent::mouseLocation 查询全局光标逻辑坐标（无需辅助功能权限即可零漂移对齐）
    pub fn query_cursor_top_left_logical() -> Option<(f32, f32)> {
        let mtm = MainThreadMarker::new()?;
        let screens = NSScreen::screens(mtm);
        let primary = screens.firstObject()?;
        let primary_height = primary.frame().size.height;
        let loc = NSEvent::mouseLocation();
        let x = loc.x as f32;
        let y = (primary_height - loc.y) as f32;
        Some((x, y))
    }

    /// 使用 AppKit 主线程全局鼠标监听器捕获左/右/中键与滚轮（避免 rdev 在 macOS 后台线程触碰键盘 TSM 崩溃）
    pub struct GlobalMouseMonitor {
        token: Option<Retained<AnyObject>>,
    }

    impl GlobalMouseMonitor {
        pub fn install(tx: Sender<GlobalInput>) -> Self {
            let mask = NSEventMask::LeftMouseDown
                | NSEventMask::LeftMouseUp
                | NSEventMask::RightMouseDown
                | NSEventMask::RightMouseUp
                | NSEventMask::OtherMouseDown
                | NSEventMask::OtherMouseUp
                | NSEventMask::ScrollWheel;

            let block = RcBlock::new(move |event_ptr: NonNull<NSEvent>| {
                let event = unsafe { event_ptr.as_ref() };
                match event.r#type() {
                    NSEventType::LeftMouseDown => {
                        let _ = tx.send(GlobalInput::MouseDown(MouseButton::Left));
                    }
                    NSEventType::LeftMouseUp => {
                        let _ = tx.send(GlobalInput::MouseUp(MouseButton::Left));
                    }
                    NSEventType::RightMouseDown => {
                        let _ = tx.send(GlobalInput::MouseDown(MouseButton::Right));
                    }
                    NSEventType::RightMouseUp => {
                        let _ = tx.send(GlobalInput::MouseUp(MouseButton::Right));
                    }
                    NSEventType::OtherMouseDown => {
                        let _ = tx.send(GlobalInput::MouseDown(MouseButton::Middle));
                    }
                    NSEventType::OtherMouseUp => {
                        let _ = tx.send(GlobalInput::MouseUp(MouseButton::Middle));
                    }
                    NSEventType::ScrollWheel => {
                        let dx = event.scrollingDeltaX() as f32;
                        let dy = event.scrollingDeltaY() as f32;
                        if dy.abs() > 0.01 || dx.abs() > 0.01 {
                            let _ = tx.send(GlobalInput::Scroll {
                                delta_x: dx,
                                delta_y: dy,
                            });
                        }
                    }
                    _ => {}
                }
            });

            let token = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);
            if token.is_some() {
                info!("macOS 全局鼠标点击与滚轮监听已注册");
            }
            Self { token }
        }
    }

    impl Drop for GlobalMouseMonitor {
        fn drop(&mut self) {
            if let Some(token) = self.token.take() {
                unsafe {
                    NSEvent::removeMonitor(&token);
                }
            }
        }
    }
}
