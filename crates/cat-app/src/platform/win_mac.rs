use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cat_core::{CatWorld, GlobalInput, tr, tr_format};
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

use crate::config::{AppConfig, activate_skin};
use crate::tray::{TrayCommand, TrayController};

#[cfg(target_os = "windows")]
mod layered;
#[cfg(target_os = "macos")]
mod macos_display;
#[cfg(target_os = "windows")]
mod windows_renderer;
#[cfg(any(target_os = "windows", test))]
mod windows_startup;
#[cfg(target_os = "windows")]
use windows_renderer::WindowsRenderer as DesktopRenderer;
#[cfg(target_os = "macos")]
type DesktopRenderer = CatRenderer<'static>;

struct WinMacApp {
    config: AppConfig,
    config_path: Option<PathBuf>,
    world: CatWorld,
    dot_style: DotStyle,
    input_tx: Sender<GlobalInput>,
    input_rx: Receiver<GlobalInput>,

    fatal_error: Option<String>,
    window: Option<Arc<Window>>,
    renderer: Option<DesktopRenderer>,
    tray: Option<TrayController>,
    #[cfg(target_os = "windows")]
    window_origin_logical: (f32, f32),
    #[cfg(target_os = "macos")]
    layout: Option<macos_display::Layout>,
    #[cfg(target_os = "macos")]
    retry_displays_after: Option<Instant>,
    scale_factor: f32,
    last_tick: Instant,
    frame_fps: u32,
    pointer_activity: Instant,
    last_cursor_pos: Option<(f32, f32)>,

    #[cfg(target_os = "macos")]
    _mac_monitor: Option<macos_native::GlobalMouseMonitor>,
}

impl WinMacApp {
    fn new(config: AppConfig, config_path: Option<PathBuf>) -> Self {
        let (input_tx, input_rx) = unbounded();
        let mut world = CatWorld::new(config.to_physics_params());
        world.show_cat = config.display.show_cat;
        world.dot_mode = config.resolved_dot_mode();
        let dot_style = config.to_dot_style();
        let frame_fps = config.display.fps_limit.clamp(15, 240);
        Self {
            config,
            config_path,
            world,
            dot_style,
            input_tx,
            input_rx,
            fatal_error: None,
            window: None,
            renderer: None,
            tray: None,
            #[cfg(target_os = "windows")]
            window_origin_logical: (0.0, 0.0),
            #[cfg(target_os = "macos")]
            layout: None,
            #[cfg(target_os = "macos")]
            retry_displays_after: None,
            scale_factor: 1.0,
            last_tick: Instant::now(),
            frame_fps,
            pointer_activity: Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
            last_cursor_pos: None,
            #[cfg(target_os = "macos")]
            _mac_monitor: None,
        }
    }

    fn load_skin(&mut self) -> SkinSource {
        let source = self
            .config
            .load_skin(&mut self.world, self.config_path.as_deref());
        self.config.apply_follow(&mut self.world);
        source
    }

    fn create_overlay(
        &mut self,
        event_loop: &ActiveEventLoop,
        attrs: WindowAttributes,
    ) -> Result<(Arc<Window>, DesktopRenderer), String> {
        let create_window = || create_overlay_window(event_loop, attrs.clone());
        let window = create_window()?;
        let gpu = create_gpu_renderer(&window, || self.load_skin());
        #[cfg(target_os = "macos")]
        return Ok((window, gpu?));

        #[cfg(target_os = "windows")]
        match gpu {
            Ok(renderer) => Ok((window, DesktopRenderer::Gpu(Box::new(renderer)))),
            Err(err) => {
                // A Vulkan/GL probe can leave a child surface on the HWND.
                // A layered bitmap needs its own clean window for per-pixel color.
                warn!(%err, "{}", tr!(
                    "改用 Windows 分层窗口绘制桌宠",
                    "Windows のレイヤードウィンドウで描画します",
                    "Using a Windows layered bitmap for transparency"
                ));
                let fresh = create_window()?;
                let renderer = DesktopRenderer::layered(&fresh, self.load_skin())?;
                Ok((fresh, renderer))
            }
        }
    }

    fn reload_config(&mut self) {
        let (reloaded, path) = AppConfig::load(self.config_path.as_deref());
        self.config_path = path;
        self.config = reloaded;
        self.world.params = self.config.to_physics_params();
        self.world.set_scale(self.world.params.cat_scale);
        self.world.show_cat = self.config.display.show_cat;
        self.world.dot_mode = self.config.resolved_dot_mode();
        self.dot_style = self.config.to_dot_style();
        let skin = self.load_skin();
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.reload_skin(skin);
        }
        self.frame_fps = self
            .config
            .display
            .target_fps(&self.world.snapshot(), false);
        if let Some(tray) = self.tray.as_mut() {
            tray.set_visible(self.world.show_cat);
            tray.set_active_coat(self.world.coat);
            tray.set_active_dot_mode(self.world.dot_mode);
            tray.set_active_language(self.config.display.language, self.world.params.cat_scale);
            tray.sync_skin(&self.config);
        }
    }

    fn poll_platform_input(&mut self) {
        // Deliver the event's own position before its button state, even
        // when a click and the crossing land in the same redraw interval.
        while let Ok(input) = self.input_rx.try_recv() {
            match input {
                GlobalInput::PointerMove { x, y } => self.pointer_moved(x, y),
                other => self.world.push_input(other),
            }
        }
        #[cfg(target_os = "macos")]
        let pos = macos_native::query_cursor_top_left_logical();
        #[cfg(target_os = "windows")]
        let pos = windows_native::query_cursor_physical();
        if let Some((x, y)) = pos {
            self.pointer_moved(x, y);
        }
    }

    #[cfg(target_os = "windows")]
    fn pointer_moved(&mut self, x: f32, y: f32) {
        self.world.push_input(GlobalInput::PointerMove {
            x: x / self.scale_factor - self.window_origin_logical.0,
            y: y / self.scale_factor - self.window_origin_logical.1,
        });
    }

    #[cfg(target_os = "macos")]
    fn pointer_moved(&mut self, x: f32, y: f32) {
        if let Some((x, y)) = self.layout.as_ref().and_then(|l| l.point(x, y)) {
            self.world.push_input(GlobalInput::PointerMove { x, y });
        }
    }

    #[cfg(target_os = "macos")]
    fn sync_displays(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        // Keep the primary usable while a newly connected monitor is still
        // negotiating a drawable. Don't probe a failed surface every frame.
        let primary_only = self
            .retry_displays_after
            .is_some_and(|t| t > Instant::now());
        let Some(layout) = macos_display::Layout::current(primary_only) else {
            return Ok(());
        };
        if self.layout.as_ref() == Some(&layout) {
            return Ok(());
        }
        let (Some(window), Some(renderer)) = (&self.window, &mut self.renderer) else {
            return Ok(());
        };
        // Changing the pointer's screen never changes this layout. In
        // particular, don't resize, re-anchor or restart an animation on a
        // click or on any of the samples either side of a shared edge.
        if self
            .layout
            .as_ref()
            .is_none_or(|l| l.displays != layout.displays)
        {
            let primary = layout.displays[0];
            macos_native::fit_overlay(window, primary.frame);
            let mut others = Vec::new();
            for &display in &layout.displays[1..] {
                let attrs = overlay_attributes().with_visible(false);
                let extra = create_overlay_window(event_loop, attrs)?;
                macos_native::fit_overlay(&extra, display.frame);
                others.push((layout.view(display), extra));
            }
            renderer.set_displays(
                layout.view(primary),
                others
                    .iter()
                    .map(|(view, window)| (*view, Arc::clone(window))),
            )?;
            for (_, window) in others {
                macos_native::show_overlay(&window);
            }
            self.world.set_bounds(layout.size.0, layout.size.1);
            // A new coordinate origin is possible on hot-plug, e.g. when
            // removing the leftmost display. Old coordinates then refer to
            // a different part of the desktop, including any old footprints.
            if self
                .layout
                .as_ref()
                .is_some_and(|old| old.origin != layout.origin)
                && let Some((x, y)) = macos_native::query_cursor_top_left_logical()
                && let Some((x, y)) = layout.point(x, y)
            {
                self.world.switch_screen(layout.size.0, layout.size.1, x, y);
                renderer.reset_motion();
            }
        }
        renderer.set_work_areas(&layout.work_areas());
        self.layout = Some(layout);
        Ok(())
    }
}

fn overlay_attributes() -> WindowAttributes {
    let attrs = WindowAttributes::default()
        .with_title("Custom Cursor")
        .with_transparent(true)
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop);
    #[cfg(target_os = "windows")]
    let attrs = attrs.with_window_icon(
        winit::window::Icon::from_rgba(crate::tray::app_icon_pixels(), 32, 32).ok(),
    );
    #[cfg(target_os = "macos")]
    let attrs = {
        use winit::platform::macos::WindowAttributesExtMacOS;
        attrs.with_has_shadow(false).with_active(false)
    };
    attrs
}

fn create_overlay_window(
    event_loop: &ActiveEventLoop,
    attrs: WindowAttributes,
) -> Result<Arc<Window>, String> {
    let window = event_loop.create_window(attrs).map_err(|err| {
        tr_format!(
            "创建透明悬浮窗口失败：{err}",
            "透明なオーバーレイウィンドウを作成できませんでした：{err}",
            "Could not create the transparent overlay window: {err}"
        )
    })?;
    window.set_cursor_hittest(false).map_err(|err| {
        tr_format!(
            "无法启用鼠标穿透：{err}",
            "マウスのクリック透過を有効にできませんでした：{err}",
            "Could not enable mouse click-through: {err}"
        )
    })?;
    #[cfg(target_os = "macos")]
    macos_native::configure_overlay_window(&window);
    Ok(Arc::new(window))
}

fn create_gpu_renderer(
    window: &Arc<Window>,
    load_skin: impl FnOnce() -> SkinSource,
) -> Result<CatRenderer<'static>, String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let surface = instance.create_surface(Arc::clone(window)).map_err(|err| {
        tr_format!(
            "创建 wgpu 表面失败：{err}",
            "wgpu サーフェスを作成できませんでした：{err}",
            "Could not create the wgpu surface: {err}"
        )
    })?;
    let size = window.inner_size();
    CatRenderer::with_skin_loader(
        &instance,
        surface,
        size.width,
        size.height,
        window.scale_factor() as f32,
        load_skin,
    )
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
            None => (
                PhysicalPosition::new(0, 0),
                PhysicalSize::new(1920, 1080),
                1.0,
            ),
        };

        let attrs = overlay_attributes()
            .with_position(pos)
            .with_inner_size(size);
        #[cfg(target_os = "windows")]
        let attrs = windows_startup::attributes(attrs);

        let (window, renderer) = match self.create_overlay(event_loop, attrs) {
            Ok(overlay) => overlay,
            Err(err) => {
                self.fatal_error = Some(err);
                event_loop.exit();
                return;
            }
        };
        let inner = window.inner_size();
        self.scale_factor = window.scale_factor() as f32;
        #[cfg(target_os = "windows")]
        {
            let inner_pos = window.inner_position().unwrap_or(pos);
            self.window_origin_logical = (
                inner_pos.x as f32 / self.scale_factor,
                inner_pos.y as f32 / self.scale_factor,
            );
        }

        #[cfg(target_os = "macos")]
        {
            self._mac_monitor = Some(macos_native::GlobalMouseMonitor::install(
                self.input_tx.clone(),
            ));
        }

        self.tray = Some(TrayController::try_new(
            self.world.coat,
            self.world.dot_mode,
            self.world.params.cat_scale,
            &self.config,
        ));
        #[cfg(target_os = "windows")]
        {
            if let Err(err) = windows_startup::present_then_show(
                |reconfigure| {
                    if reconfigure {
                        renderer.reconfigure_surface();
                    }
                    renderer.present_transparent_frame()
                },
                || window.set_visible(true),
                || windows_native::configure_overlay_window(&window),
            ) {
                self.fatal_error = Some(tr_format!(
                    "无法提交首帧透明画面：{err}",
                    "透明な初期フレームを表示できませんでした：{err}",
                    "Could not present the first transparent frame: {err}"
                ));
                event_loop.exit();
                return;
            }
            windows_native::spawn_rdev_listener(self.input_tx.clone());
        }
        self.renderer = Some(renderer);
        self.window = Some(window);
        self.last_tick = Instant::now();
        info!(
            width = inner.width,
            height = inner.height,
            scale = self.scale_factor,
            "{}",
            tr!(
                "Custom Cursor 透明置顶穿透窗口已启动",
                "Custom Cursor のクリックを透過する最前面ウィンドウを表示しました",
                "Opened the always-on-top, click-through Custom Cursor overlay"
            )
        );
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // Ignore queued events belonging to a discarded GPU probe window.
        if self.window.as_ref().is_none_or(|win| win.id() != id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            // AppKit delivers pending geometry events after setFrame. On macOS
            // the current NSScreen geometry is applied together at redraw.
            #[cfg(target_os = "windows")]
            WindowEvent::Moved(new_pos) => {
                self.window_origin_logical = (
                    new_pos.x as f32 / self.scale_factor,
                    new_pos.y as f32 / self.scale_factor,
                );
            }
            #[cfg(target_os = "windows")]
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = self.renderer.as_mut()
                    && let Err(err) =
                        renderer.resize(new_size.width, new_size.height, self.scale_factor)
                {
                    self.fatal_error = Some(err);
                    event_loop.exit();
                }
            }
            #[cfg(target_os = "windows")]
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = scale_factor as f32;
                if let (Some(win), Some(renderer)) = (self.window.as_ref(), self.renderer.as_mut())
                {
                    if let Ok(pos) = win.inner_position() {
                        self.window_origin_logical = (
                            pos.x as f32 / self.scale_factor,
                            pos.y as f32 / self.scale_factor,
                        );
                    }
                    let s = win.inner_size();
                    if let Err(err) = renderer.resize(s.width, s.height, self.scale_factor) {
                        self.fatal_error = Some(err);
                        event_loop.exit();
                        return;
                    }
                    windows_native::configure_overlay_window(win);
                }
            }
            WindowEvent::RedrawRequested => {
                #[cfg(target_os = "windows")]
                if let Some(renderer) = self.renderer.as_ref() {
                    let (width, height) = renderer.viewport_logical();
                    self.world.set_bounds(width, height);
                }
                #[cfg(target_os = "macos")]
                if let Err(err) = self.sync_displays(event_loop) {
                    self.retry_displays_after = Some(Instant::now() + Duration::from_secs(5));
                    warn!(%err, "{}", tr!(
                        "无法更新桌面屏幕布局",
                        "ディスプレイの配置を更新できませんでした",
                        "Could not update display layout"
                    ));
                }
                self.poll_platform_input();
                let cmds = self
                    .tray
                    .as_mut()
                    .map(|t| t.poll_commands(&self.config, &mut self.config_path, &mut self.world))
                    .unwrap_or_default();
                for cmd in cmds {
                    match cmd {
                        TrayCommand::ToggleCat => {
                            self.world.show_cat = !self.world.show_cat;
                            if let Some(tray) = &mut self.tray {
                                tray.set_visible(self.world.show_cat);
                            }
                        }
                        TrayCommand::Preview(input) => self.world.push_input(input),
                        TrayCommand::SetLanguage(language) => {
                            self.config.set_language(language, &mut self.config_path);
                            if let Some(tray) = &mut self.tray {
                                tray.set_active_language(language, self.world.params.cat_scale);
                                tray.sync_skin(&self.config);
                            }
                        }
                        TrayCommand::SetScale(scale) => {
                            let active = self.config.set_scale(scale, &mut self.config_path);
                            self.world.set_scale(active);
                            if let Some(tray) = self.tray.as_ref() {
                                tray.set_active_scale(active);
                            }
                        }
                        TrayCommand::SetDotMode(mode) => {
                            self.world.dot_mode = mode;
                            if let Some(tray) = self.tray.as_ref() {
                                tray.set_active_dot_mode(mode);
                            }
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
                            let skin =
                                activate_skin(&mut self.world, coat, SkinSource::ProceduralVector);
                            self.config.apply_follow(&mut self.world);
                            if let Some(renderer) = self.renderer.as_mut() {
                                renderer.reload_skin(skin);
                            }
                            if let Some(tray) = self.tray.as_mut() {
                                tray.use_temporary_coat(&mut self.config, coat);
                            }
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
                        TrayCommand::ReloadConfig => self.reload_config(),
                        TrayCommand::Quit => {
                            event_loop.exit();
                            return;
                        }
                    }
                }

                let now = Instant::now();
                let dt = (now - self.last_tick).as_secs_f32();
                self.last_tick = now;
                self.world.step(dt);

                let snap = self.world.snapshot();
                if snap.has_cursor {
                    if self.last_cursor_pos != Some(snap.cursor_pos) {
                        if self.last_cursor_pos.is_some() {
                            self.pointer_activity = Instant::now();
                        }
                        self.last_cursor_pos = Some(snap.cursor_pos);
                    }
                } else {
                    self.last_cursor_pos = None;
                }
                let pointer_active = self.pointer_activity.elapsed() < Duration::from_millis(500);
                self.frame_fps = self.config.display.target_fps(&snap, pointer_active);
                if let Some(renderer) = self.renderer.as_mut() {
                    match renderer.render(&snap, &self.dot_style, self.world.params.cat_scale) {
                        Ok(()) => {}
                        Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            renderer.reconfigure_surface();
                        }
                        Err(wgpu::SurfaceError::Timeout) => {}
                        Err(err) => {
                            warn!(%err, "{}", tr!(
                                "渲染帧异常",
                                "フレームを描画できませんでした",
                                "Could not render the frame",
                            ))
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let fps = self.frame_fps.clamp(15, 240) as f64;
        let interval = Duration::from_secs_f64(1.0 / fps);
        let mut next = self.last_tick + interval;
        let now = Instant::now();
        if now >= next
            && let Some(win) = self.window.as_ref()
        {
            win.request_redraw();
            next = now + interval;
        }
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
    let event_loop = builder.build().map_err(|e| {
        tr_format!(
            "创建事件循环失败: {e}",
            "イベントループを作成できませんでした: {e}",
            "Could not create the event loop: {e}"
        )
    })?;
    let mut app = WinMacApp::new(config, config_path);
    event_loop.run_app(&mut app).map_err(|e| {
        tr_format!(
            "运行事件循环失败: {e}",
            "イベントループを実行できませんでした: {e}",
            "Could not run the event loop: {e}"
        )
    })?;
    match app.fatal_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(target_os = "windows")]
mod windows_native {
    use crate::platform::mouse::{self, Buttons, NOTCH};
    use cat_core::{GlobalInput, MouseButton, tr};
    use crossbeam_channel::Sender;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tracing::{info, warn};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT},
        UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos,
            WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT,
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
            let next = (ex & !(WS_EX_APPWINDOW as isize))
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
        info!(
            "{}",
            tr!(
                "Windows 扩展样式已设置（WS_EX_TOOLWINDOW + 置顶穿透）",
                "Windows の拡張スタイルを設定しました（WS_EX_TOOLWINDOW、最前面表示、クリック透過）",
                "Applied Windows extended styles (WS_EX_TOOLWINDOW, always on top, click-through)"
            )
        );
    }

    pub fn query_cursor_physical() -> Option<(f32, f32)> {
        let mut pt = POINT { x: 0, y: 0 };
        let ok = unsafe { GetCursorPos(&mut pt) };
        (ok != 0).then_some((pt.x as f32, pt.y as f32))
    }

    fn ctrl_pressed() -> bool {
        unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) < 0 }
    }

    pub fn spawn_rdev_listener(tx: Sender<GlobalInput>) {
        std::thread::Builder::new()
            .name("cat-rdev-win".into())
            .spawn(move || {
                let buttons = Buttons::default();
                let res = rdev::listen(move |event| match event.event_type {
                    rdev::EventType::MouseMove { x, y } => {
                        let _ = tx.send(GlobalInput::PointerMove {
                            x: x as f32,
                            y: y as f32,
                        });
                    }
                    rdev::EventType::ButtonPress(b) => {
                        if let Some(btn) = map_button(b) {
                            if let Some((x, y)) = query_cursor_physical() {
                                let _ = tx.send(GlobalInput::PointerMove { x, y });
                            }
                            let _ = tx.send(buttons.event(btn, true, ctrl_pressed()));
                        }
                    }
                    rdev::EventType::ButtonRelease(b) => {
                        if let Some(btn) = map_button(b) {
                            let _ = tx.send(buttons.event(btn, false, false));
                        }
                    }
                    rdev::EventType::Wheel { delta_x, delta_y } => {
                        if let Some(input) = mouse::wheel(
                            delta_x as f32 * NOTCH,
                            delta_y as f32 * NOTCH,
                            ctrl_pressed(),
                        ) {
                            let _ = tx.send(input);
                        }
                    }
                    _ => {}
                });
                if let Err(err) = res {
                    warn!(
                        ?err,
                        "{}",
                        tr!(
                            "rdev::listen 退出，已保留 GetCursorPos 光标同步",
                            "rdev::listen が終了しました。GetCursorPos でカーソルの追跡を続けます",
                            "rdev::listen stopped. Cursor tracking continues with GetCursorPos"
                        )
                    );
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

    #[test]
    fn only_the_three_primary_windows_buttons_are_mapped() {
        assert_eq!(map_button(rdev::Button::Left), Some(MouseButton::Left));
        assert_eq!(map_button(rdev::Button::Right), Some(MouseButton::Right));
        assert_eq!(map_button(rdev::Button::Middle), Some(MouseButton::Middle));
        assert_eq!(map_button(rdev::Button::Unknown(1)), None);
        assert_eq!(map_button(rdev::Button::Unknown(2)), None);
    }
}

#[cfg(target_os = "macos")]
mod macos_native {
    use crate::platform::mouse::{self, Buttons};
    use std::ptr::NonNull;

    use block2::RcBlock;
    use cat_core::{GlobalInput, MouseButton, tr};
    use crossbeam_channel::Sender;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSColor, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSScreen, NSView,
        NSWindow, NSWindowCollectionBehavior,
    };
    use objc2_foundation::MainThreadMarker;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tracing::info;
    use winit::window::Window;

    fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        // SAFETY: winit owns the NSView for the lifetime of this handle.
        // Both callers run in the main-thread event loop.
        let view = unsafe { &*appkit.ns_view.cast::<NSView>().as_ptr() };
        view.window()
    }

    pub fn fit_overlay(window: &Window, frame: objc2_foundation::NSRect) {
        if let Some(window) = ns_window(window)
            && window.frame() != frame
        {
            window.setFrame_display(frame, false);
        }
    }

    pub fn show_overlay(window: &Window) {
        if let Some(window) = ns_window(window) {
            // Winit's set_visible(true) would also take keyboard focus.
            window.orderFront(None);
        }
    }

    /// 配置 macOS NSWindow 跨所有 Space 与全屏应用置顶、完全透明、忽略鼠标事件
    pub fn configure_overlay_window(window: &Window) {
        if let Some(ns_window) = ns_window(window) {
            ns_window.setOpaque(false);
            ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
            ns_window.setHasShadow(false);
            ns_window.setIgnoresMouseEvents(true);
            ns_window.setLevel(1000);
            ns_window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            info!(
                "{}",
                tr!(
                    "macOS NSWindow 已启用跨 Space / 全屏置顶与完全鼠标穿透",
                    "macOS の全デスクトップとフルスクリーンで NSWindow の最前面表示とクリック透過を有効にしました",
                    "Enabled an always-on-top, click-through NSWindow across macOS Spaces and full-screen apps"
                )
            );
        }
    }

    /// 通过 AppKit NSEvent::mouseLocation 查询全局光标逻辑坐标（无需辅助功能权限即可零漂移对齐）
    pub fn query_cursor_top_left_logical() -> Option<(f32, f32)> {
        top_left(NSEvent::mouseLocation())
    }

    fn top_left(loc: objc2_foundation::NSPoint) -> Option<(f32, f32)> {
        let mtm = MainThreadMarker::new()?;
        let screens = NSScreen::screens(mtm);
        let primary = screens.firstObject()?;
        let primary_height = primary.frame().size.height;
        let x = loc.x as f32;
        let y = (primary_height - loc.y) as f32;
        Some((x, y))
    }

    fn physical_button(kind: NSEventType, number: isize) -> Option<(MouseButton, bool)> {
        match kind {
            NSEventType::LeftMouseDown => Some((MouseButton::Left, true)),
            NSEventType::LeftMouseUp => Some((MouseButton::Left, false)),
            NSEventType::RightMouseDown => Some((MouseButton::Right, true)),
            NSEventType::RightMouseUp => Some((MouseButton::Right, false)),
            NSEventType::OtherMouseDown if number == 2 => Some((MouseButton::Middle, true)),
            NSEventType::OtherMouseUp if number == 2 => Some((MouseButton::Middle, false)),
            _ => None,
        }
    }

    fn wheel(dx: f32, dy: f32, precise: bool, ctrl: bool) -> Option<GlobalInput> {
        // AppKit 横向增量向左为正。触控板直接给出点数，普通滚轮给出行数。
        let unit = if precise { 1.0 } else { 16.0 };
        mouse::wheel(-dx * unit, dy * unit, ctrl)
    }

    fn forward(event: &NSEvent, buttons: &Buttons, tx: &Sender<GlobalInput>) {
        let kind = event.r#type();
        let ctrl = event
            .modifierFlags()
            .contains(NSEventModifierFlags::Control);
        if kind == NSEventType::ScrollWheel {
            if let Some(input) = wheel(
                event.scrollingDeltaX() as f32,
                event.scrollingDeltaY() as f32,
                event.hasPreciseScrollingDeltas(),
                ctrl,
            ) {
                let _ = tx.send(input);
            }
        } else if let Some((button, down)) = physical_button(kind, event.buttonNumber()) {
            // 使用事件发生时的坐标，避免快速点击、拖动结束时取到下一帧的位置。
            let mut loc = event.locationInWindow();
            if let Some(mtm) = MainThreadMarker::new()
                && let Some(window) = event.window(mtm)
            {
                loc = window.convertPointToScreen(loc);
            }
            if let Some((x, y)) = top_left(loc) {
                let _ = tx.send(GlobalInput::PointerMove { x, y });
            }
            let _ = tx.send(buttons.event(button, down, ctrl));
        }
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

            let buttons = Buttons::default();
            let block = RcBlock::new(move |event_ptr: NonNull<NSEvent>| {
                let event = unsafe { event_ptr.as_ref() };
                forward(event, &buttons, &tx);
            });

            let token = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);
            if token.is_some() {
                info!(
                    "{}",
                    tr!(
                        "macOS 全局鼠标点击与滚轮监听已注册",
                        "macOS でグローバルなマウスクリックとスクロールの監視を開始しました",
                        "Registered global mouse click and scroll events on macOS"
                    )
                );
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

    #[cfg(test)]
    mod tests {
        use super::*;

        use cat_core::{CatAction, CatWorld};
        use cat_render::rig::ProceduralCatRig;
        use objc2_core_graphics::{
            CGEvent, CGEventFlags, CGEventType, CGMouseButton, CGScrollEventUnit,
        };

        // CGEvent 保留了 OtherMouse 的真实键号。事件只在进程内转成 NSEvent，
        // 经实际监听回调、控制器和骨骼渲染器回放，不向桌面发出鼠标操作。
        #[test]
        fn appkit_button_events_reach_the_correct_paw_and_impact_frame() {
            let mut raised = Vec::new();
            for (button, ctrl, action, hit) in [
                (0, false, CatAction::PawLeft, 11),
                (1, false, CatAction::PawRight, 11),
                (2, false, CatAction::PawBoth, 13),
                (0, true, CatAction::PawRight, 11),
                (3, false, CatAction::Idle, 0),
                (4, false, CatAction::Idle, 0),
            ] {
                let (tx, rx) = crossbeam_channel::unbounded();
                let buttons = Buttons::default();
                let kinds = match button {
                    0 => [CGEventType::LeftMouseDown, CGEventType::LeftMouseUp],
                    1 => [CGEventType::RightMouseDown, CGEventType::RightMouseUp],
                    _ => [CGEventType::OtherMouseDown, CGEventType::OtherMouseUp],
                };
                for (i, kind) in kinds.into_iter().enumerate() {
                    let event = CGEvent::new_mouse_event(
                        None,
                        kind,
                        objc2_foundation::NSPoint::new(300., 300.),
                        CGMouseButton(button),
                    )
                    .unwrap();
                    CGEvent::set_flags(
                        Some(&event),
                        if i == 0 && ctrl {
                            CGEventFlags::MaskControl
                        } else {
                            CGEventFlags::empty()
                        },
                    );
                    forward(&NSEvent::eventWithCGEvent(&event).unwrap(), &buttons, &tx);
                }
                let mut world = CatWorld::new(Default::default());
                world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
                let mut rig = ProceduralCatRig::new();
                rig.render_frame(&world.snapshot());
                for input in rx.try_iter() {
                    world.push_input(input);
                }
                assert_eq!(
                    world.snapshot().action,
                    action,
                    "button {button}, ctrl {ctrl}"
                );
                if hit == 0 {
                    continue;
                }
                for frame in 1..=hit {
                    world.step(1. / 60.);
                    let state = world.snapshot();
                    assert_eq!(state.click_ripple.is_some(), frame == hit);
                    let image = rig.render_frame(&state);
                    if frame == 7 {
                        raised.push(image.to_vec());
                    }
                }
            }
            assert!(raised[0] != raised[1] && raised[0] != raised[2] && raised[1] != raised[2]);
            assert!(raised[1] == raised[3], "Ctrl+左键应和右键显示同一帧");
        }

        #[test]
        fn appkit_scroll_reverses_the_roll_and_excludes_zoom() {
            let (tx, rx) = crossbeam_channel::unbounded();
            let buttons = Buttons::default();
            for (dx, dy, ctrl, expected) in
                [(0, 90, false, -1.), (-90, 1, false, 1.), (0, 90, true, 0.)]
            {
                let e =
                    CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, dy, dx, 0)
                        .unwrap();
                CGEvent::set_flags(
                    Some(&e),
                    if ctrl {
                        CGEventFlags::MaskControl
                    } else {
                        CGEventFlags::empty()
                    },
                );
                forward(&NSEvent::eventWithCGEvent(&e).unwrap(), &buttons, &tx);
                let mut world = CatWorld::new(Default::default());
                world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
                for input in rx.try_iter() {
                    world.push_input(input);
                }
                world.step(1. / 60.);
                assert_eq!(world.snapshot().roll_direction, expected);
            }
        }

        #[test]
        fn appkit_wheel_normalizes_direction_and_line_units() {
            assert_eq!(
                wheel(-1.0, 2.0, false, false),
                Some(GlobalInput::Scroll {
                    delta_x: 16.0,
                    delta_y: 32.0
                })
            );
            assert_eq!(
                wheel(1.0, -2.0, true, false),
                Some(GlobalInput::Scroll {
                    delta_x: -1.0,
                    delta_y: -2.0
                })
            );
            assert_eq!(wheel(0.0, 4.0, true, true), None);
        }
    }
}
