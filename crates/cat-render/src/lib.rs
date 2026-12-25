mod model;
mod pose;
pub mod procedural;
pub mod rig;
mod safe_area;
#[cfg(any(target_os = "windows", test))]
pub mod software;

use std::path::Path;

use bytemuck::{Pod, Zeroable};
use cat_core::{DotMode, RenderState, SpriteSheetMeta, tr, tr_format};
use tracing::{info, warn};

use crate::rig::{ProceduralCatRig, RIG_TEX_SIZE};
use crate::safe_area::{Frame, SafeArea};

/// 定位圆点视觉样式配置（常驻模式为白芯 + 1px 黑色高对比度描边；智能模式为柔和三层同心环）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DotStyle {
    pub radius: f32,
    pub stroke_width: f32,
    pub fill_rgba: [f32; 4],
    pub stroke_rgba: [f32; 4],
}

impl Default for DotStyle {
    fn default() -> Self {
        Self {
            radius: 4.0,
            stroke_width: 1.0,
            fill_rgba: [1.0, 1.0, 1.0, 1.0],
            stroke_rgba: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// 精灵图图集数据（用于外部自定义 PNG + TOML/JSON 皮肤）
#[derive(Debug, Clone)]
pub struct SkinAtlas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub meta: SpriteSheetMeta,
}

impl SkinAtlas {
    pub fn builtin() -> Self {
        let (width, height, rgba, meta) = procedural::generate_builtin_cat_sheet();
        Self {
            width,
            height,
            rgba,
            meta,
        }
    }

    pub fn load_from_files(png_path: &Path, meta_path: Option<&Path>) -> Result<Self, String> {
        let img = image::open(png_path)
            .map_err(|e| {
                tr_format!(
                    "无法加载精灵图 {}: {e}",
                    "スプライトシート {} を読み込めませんでした: {e}",
                    "Could not load sprite sheet {}: {e}",
                    png_path.display()
                )
            })?
            .to_rgba8();
        let (width, height) = img.dimensions();
        let meta = match meta_path {
            Some(path) => {
                let raw = std::fs::read_to_string(path).map_err(|e| {
                    tr_format!(
                        "无法读取精灵图配置 {}: {e}",
                        "スプライト設定ファイル {} を読み込めませんでした: {e}",
                        "Could not read sprite metadata from {}: {e}",
                        path.display()
                    )
                })?;
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ext == "json" {
                    SpriteSheetMeta::from_json_str(&raw).map_err(|e| {
                        tr_format!(
                            "JSON 帧配置解析失败: {e}",
                            "JSON 形式のフレーム設定を解析できませんでした: {e}",
                            "Could not parse JSON frame data: {e}"
                        )
                    })?
                } else {
                    SpriteSheetMeta::from_toml_str(&raw).map_err(|e| {
                        tr_format!(
                            "TOML 帧配置解析失败: {e}",
                            "TOML 形式のフレーム設定を解析できませんでした: {e}",
                            "Could not parse TOML frame data: {e}"
                        )
                    })?
                }
            }
            None => {
                let mut m = SpriteSheetMeta::builtin_default();
                m.sheet_width = width;
                m.sheet_height = height;
                m
            }
        };
        Ok(Self {
            width,
            height,
            rgba: img.into_raw(),
            meta,
        })
    }
}

/// 猫咪外观渲染来源：默认使用丝滑的实时 3D 骨骼矢量贴纸猫，也支持外部 PNG 精灵图
#[derive(Debug, Clone)]
pub enum SkinSource {
    ProceduralVector,
    ExternalSprite(SkinAtlas),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    viewport_logical: [f32; 2],
    premultiplied: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct SpriteUniform {
    center_logical: [f32; 2],
    size_logical: [f32; 2],
    uv_rect: [f32; 4],
    flip_x: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct DotUniform {
    center_logical: [f32; 2],
    radius: f32,
    stroke_width: f32,
    fill_rgba: [f32; 4],
    stroke_rgba: [f32; 4],
    scale_factor: f32,
    premultiplied: u32,
    style_mode: u32,
    alpha: f32,
}

/// 100% 跨平台 wgpu 透明叠加渲染器（实时 3D 骨骼矢量贴纸猫 + 智能/高对比度 SDF 定位圆点 + 点击涟漪）
pub struct CatRenderer<'window> {
    surface: wgpu::Surface<'window>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    scale_factor: f32,
    premultiplied: bool,

    screen_buf: wgpu::Buffer,
    screen_bind_group: wgpu::BindGroup,

    sprite_buf: wgpu::Buffer,
    sprite_bind_group_layout: wgpu::BindGroupLayout,
    sprite_bind_group: wgpu::BindGroup,
    sprite_texture: wgpu::Texture,
    sprite_sampler_linear: wgpu::Sampler,
    sprite_sampler_nearest: wgpu::Sampler,
    sprite_pipeline: wgpu::RenderPipeline,

    dot_buf: wgpu::Buffer,
    dot_bind_group: wgpu::BindGroup,
    ripples: [(wgpu::Buffer, wgpu::BindGroup); 4],
    dot_pipeline: wgpu::RenderPipeline,

    rig: ProceduralCatRig,
    safe_area: SafeArea,
    external_meta: Option<SpriteSheetMeta>,
}

// Alpha support is per surface AND adapter. Auto may resolve to Opaque;
// Inherit is not a promise of transparency for a native swap chain either.
fn surface_options(
    caps: &wgpu::SurfaceCapabilities,
) -> Option<(
    wgpu::TextureFormat,
    wgpu::CompositeAlphaMode,
    wgpu::PresentMode,
)> {
    use wgpu::CompositeAlphaMode::{PostMultiplied, PreMultiplied};
    let alpha = [PreMultiplied, PostMultiplied]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))?;
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.is_srgb())
        .or_else(|| caps.formats.first().copied())?;
    let present = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
        wgpu::PresentMode::Fifo
    } else {
        *caps.present_modes.first()?
    };
    Some((format, alpha, present))
}

fn transparent_device(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
    width_px: u32,
    height_px: u32,
) -> Result<(wgpu::Device, wgpu::Queue, wgpu::SurfaceConfiguration), String> {
    // Keep the low-power preference among viable devices. A laptop's
    // integrated GPU may expose only Opaque while its other GPU works.
    let mut adapters = instance.enumerate_adapters(wgpu::Backends::all());
    adapters.sort_by_key(|a| match a.get_info().device_type {
        wgpu::DeviceType::IntegratedGpu => 0,
        wgpu::DeviceType::DiscreteGpu => 1,
        wgpu::DeviceType::Other => 2,
        wgpu::DeviceType::VirtualGpu => 3,
        wgpu::DeviceType::Cpu => 4,
    });
    for adapter in adapters {
        let info = adapter.get_info();
        let caps = surface.get_capabilities(&adapter);
        info!(gpu = %info.name, backend = ?info.backend, alpha = ?caps.alpha_modes,
                "{}", tr!("检查透明合成支持", "透過合成のサポートを確認中", "Checking overlay transparency"));
        let Some((format, alpha_mode, present_mode)) = surface_options(&caps) else {
            continue;
        };
        let limits = adapter.limits();
        if width_px.max(height_px) > limits.max_texture_dimension_2d {
            continue;
        }
        let request = adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("cat-cursor-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(limits),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        );
        match pollster::block_on(request) {
            Ok((device, queue)) => {
                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    width: width_px.max(1),
                    height: height_px.max(1),
                    present_mode,
                    alpha_mode,
                    view_formats: vec![],
                    desired_maximum_frame_latency: 1,
                };
                return Ok((device, queue, config));
            }
            Err(err) => {
                warn!(gpu = %info.name, %err, "{}", tr!(
                    "无法创建绘图设备，尝试其他适配器",
                    "描画デバイスを作成できないため、別の GPU を試します",
                    "Could not create the graphics device, trying another adapter"
                ));
            }
        }
    }
    Err(tr!(
        "没有可用于透明叠加的 GPU",
        "透明なオーバーレイに使用できる GPU がありません",
        "No usable GPU supports the transparent overlay"
    )
    .to_owned())
}

impl<'window> CatRenderer<'window> {
    pub fn new(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'window>,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        skin: SkinSource,
    ) -> Result<Self, String> {
        Self::with_skin_loader(instance, surface, width_px, height_px, scale_factor, || {
            skin
        })
    }

    /// Load large PNG atlases only once, after selecting the rendering backend.
    pub fn with_skin_loader(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'window>,
        width_px: u32,
        height_px: u32,
        scale_factor: f32,
        load_skin: impl FnOnce() -> SkinSource,
    ) -> Result<Self, String> {
        let (device, queue, config) = transparent_device(instance, &surface, width_px, height_px)?;
        let format = config.format;
        let alpha_mode = config.alpha_mode;
        let premultiplied = alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
        surface.configure(&device, &config);

        info!(
            ?format,
            ?alpha_mode,
            width = config.width,
            height = config.height,
            scale_factor,
            "{}",
            tr!(
                "wgpu 透明渲染表面初始化完成",
                "wgpu の透明な描画サーフェスを初期化しました",
                "Initialized the transparent wgpu surface"
            )
        );

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cat-cursor-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let screen_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen-uniform"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sprite_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite-uniform"),
            size: std::mem::size_of::<SpriteUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dot_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dot-uniform"),
            size: std::mem::size_of::<DotUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let sprite_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let dot_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dot-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let screen_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen-bg"),
            layout: &screen_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_buf.as_entire_binding(),
            }],
        });

        let dot_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dot-bg"),
            layout: &dot_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: dot_buf.as_entire_binding(),
            }],
        });

        // Each simultaneous hit needs its own uniform until the pass is submitted.
        let ripples = std::array::from_fn(|_| {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ripple-uniform"),
                size: std::mem::size_of::<DotUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ripple-bg"),
                layout: &dot_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            });
            (buf, group)
        });

        let sprite_sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cat-sprite-sampler-linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let sprite_sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cat-sprite-sampler-nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let (sprite_texture, sprite_bind_group, external_meta) = create_skin_resources(
            &device,
            &queue,
            &sprite_bind_group_layout,
            &sprite_buf,
            (&sprite_sampler_linear, &sprite_sampler_nearest),
            format,
            load_skin(),
        );

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cat-cursor-pipeline-layout"),
            bind_group_layouts: &[&screen_bgl, &sprite_bind_group_layout, &dot_bgl],
            push_constant_ranges: &[],
        });

        let blend = if premultiplied {
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
        } else {
            wgpu::BlendState::ALPHA_BLENDING
        };

        let target = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(blend),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let sprite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cat-sprite-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sprite"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sprite"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let dot_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cat-dot-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_dot"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_dot"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let renderer = Self {
            surface,
            device,
            queue,
            config,
            scale_factor: scale_factor.max(0.5),
            premultiplied,
            screen_buf,
            screen_bind_group,
            sprite_buf,
            sprite_bind_group_layout,
            sprite_bind_group,
            sprite_texture,
            sprite_sampler_linear,
            sprite_sampler_nearest,
            sprite_pipeline,
            dot_buf,
            dot_bind_group,
            ripples,
            dot_pipeline,
            rig: ProceduralCatRig::new(),
            safe_area: SafeArea::default(),
            external_meta,
        };
        renderer.upload_screen_uniform();
        Ok(renderer)
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32, scale_factor: f32) {
        let w = width_px.max(1);
        let h = height_px.max(1);
        let s = scale_factor.max(0.5);
        if self.config.width == w && self.config.height == h && (self.scale_factor - s).abs() < 1e-4
        {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.scale_factor = s;
        self.reset_motion();
        self.safe_area = SafeArea::default();
        self.reconfigure_surface();
        self.upload_screen_uniform();
    }

    /// Rebuild a lost swap chain even if the window size has not changed.
    pub fn reconfigure_surface(&self) {
        self.surface.configure(&self.device, &self.config);
    }

    /// 设置相对于窗口左上角的可见工作区，单位为逻辑像素。
    /// 未设置、传入无效区域或窗口尺寸改变时使用整个视口。
    pub fn set_safe_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.safe_area.set(x, y, width, height);
    }

    /// 跨屏后清除原屏幕的落脚点、动作过渡和边缘留白历史，保留 GPU 资源。
    pub fn reset_motion(&mut self) {
        self.rig.reset_motion();
        self.safe_area.reset_motion();
    }

    pub fn reload_skin(&mut self, skin: SkinSource) {
        let (tex, bg, meta) = create_skin_resources(
            &self.device,
            &self.queue,
            &self.sprite_bind_group_layout,
            &self.sprite_buf,
            (&self.sprite_sampler_linear, &self.sprite_sampler_nearest),
            self.config.format,
            skin,
        );
        self.sprite_texture = tex;
        self.sprite_bind_group = bg;
        if self.external_meta.is_some() != meta.is_some() {
            self.reset_motion();
        }
        self.external_meta = meta;
    }

    pub fn viewport_logical(&self) -> (f32, f32) {
        (
            self.config.width as f32 / self.scale_factor,
            self.config.height as f32 / self.scale_factor,
        )
    }

    fn upload_screen_uniform(&self) {
        let (vw, vh) = self.viewport_logical();
        let u = ScreenUniform {
            viewport_logical: [vw, vh],
            premultiplied: u32::from(self.premultiplied),
            _pad: 0,
        };
        self.queue
            .write_buffer(&self.screen_buf, 0, bytemuck::bytes_of(&u));
    }

    /// 渲染一帧（清屏透明 -> 点击涟漪 -> 实时矢量贴纸猫/外部精灵 -> 可选定位圆点）
    pub fn render(
        &mut self,
        state: &RenderState,
        dot_style: &DotStyle,
        cat_scale: f32,
    ) -> Result<(), wgpu::SurfaceError> {
        let frame = self.surface.get_current_texture()?;
        let scale = if cat_scale.is_finite() {
            cat_scale.clamp(0.35, 3.0)
        } else {
            1.0
        };
        if state.has_cursor && state.show_cat {
            let mut sprite_u = SpriteUniform::zeroed();
            let bounds = if let Some(meta) = &self.external_meta {
                let uv = meta.resolve_state(state);
                sprite_u.uv_rect = [uv.u0, uv.v0, uv.u1, uv.v1];
                sprite_u.flip_x = u32::from(uv.flip_x);
                Frame::External {
                    width: meta.frame_width,
                    height: meta.frame_height,
                }
            } else {
                let (rgba, bounds) = self.rig.render_scaled(state, scale);
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.sprite_texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * RIG_TEX_SIZE),
                        rows_per_image: Some(RIG_TEX_SIZE),
                    },
                    wgpu::Extent3d {
                        width: RIG_TEX_SIZE,
                        height: RIG_TEX_SIZE,
                        depth_or_array_layers: 1,
                    },
                );
                sprite_u.uv_rect = [0.0, 0.0, 1.0, 1.0];
                bounds
            };
            (sprite_u.center_logical, sprite_u.size_logical) =
                self.safe_area
                    .place(self.viewport_logical(), state, scale, bounds);
            self.queue
                .write_buffer(&self.sprite_buf, 0, bytemuck::bytes_of(&sprite_u));
        }

        let dot_mode_u = match state.dot_mode {
            DotMode::Always => 0u32,
            DotMode::Smart => 1u32,
            DotMode::Off => 0u32,
        };
        let dot_u = DotUniform {
            center_logical: [state.cursor_pos.0, state.cursor_pos.1],
            radius: dot_style.radius.max(1.0),
            stroke_width: dot_style.stroke_width.max(0.0),
            fill_rgba: dot_style.fill_rgba,
            stroke_rgba: dot_style.stroke_rgba,
            scale_factor: self.scale_factor,
            premultiplied: u32::from(self.premultiplied),
            style_mode: dot_mode_u,
            alpha: state.dot_alpha,
        };
        self.queue
            .write_buffer(&self.dot_buf, 0, bytemuck::bytes_of(&dot_u));

        for (ripple, (buf, _)) in state.ripples.iter().zip(&self.ripples) {
            let Some(((rx, ry), prog, size)) = *ripple else {
                continue;
            };
            let fade = 1.0 - prog;
            let ripple_u = DotUniform {
                center_logical: [rx, ry],
                radius: (42.0 - 34.0 * fade.powi(3)) * size * scale * cat_core::MODEL_SCALE,
                stroke_width: 0.5 + 2.5 * fade,
                fill_rgba: [0.0, 0.0, 0.0, 0.07],
                stroke_rgba: [0.965, 0.965, 0.953, 1.0],
                scale_factor: self.scale_factor,
                premultiplied: u32::from(self.premultiplied),
                style_mode: 2,
                alpha: fade,
            };
            self.queue
                .write_buffer(buf, 0, bytemuck::bytes_of(&ripple_u));
        }

        self.present(frame, Some(state));
        Ok(())
    }

    /// Prime the swap chain while the Windows overlay is still hidden.
    #[cfg(target_os = "windows")]
    pub fn present_transparent_frame(&self) -> Result<(), wgpu::SurfaceError> {
        self.present(self.surface.get_current_texture()?, None);
        Ok(())
    }

    fn present(&self, frame: wgpu::SurfaceTexture, state: Option<&RenderState>) {
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("cat-cursor-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cat-cursor-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if let Some(state) = state.filter(|s| s.has_cursor) {
                pass.set_bind_group(0, &self.screen_bind_group, &[]);
                pass.set_bind_group(1, &self.sprite_bind_group, &[]);

                // 1. 点击地面柔和扩散涟漪
                if state.show_cat {
                    pass.set_pipeline(&self.dot_pipeline);
                    for (ripple, (_, group)) in state.ripples.iter().zip(&self.ripples).rev() {
                        if ripple.is_some() {
                            pass.set_bind_group(2, group, &[]);
                            pass.draw(0..4, 0..1);
                        }
                    }
                }

                // 2. 猫咪本体
                pass.set_bind_group(2, &self.dot_bind_group, &[]);
                if state.show_cat {
                    pass.set_pipeline(&self.sprite_pipeline);
                    pass.draw(0..4, 0..1);
                }

                // 3. 定位圆点（仅当模式非 Off 且透明度 > 0 时绘制）
                if state.show_dot && state.dot_alpha > 0.005 {
                    pass.set_pipeline(&self.dot_pipeline);
                    pass.draw(0..4, 0..1);
                }
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();
    }
}

fn create_skin_resources(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sprite_buf: &wgpu::Buffer,
    (sampler_linear, sampler_nearest): (&wgpu::Sampler, &wgpu::Sampler),
    output: wgpu::TextureFormat,
    skin: SkinSource,
) -> (wgpu::Texture, wgpu::BindGroup, Option<SpriteSheetMeta>) {
    // Native overlays commonly expose non-sRGB surfaces. Match the input
    // transfer function so the shader does not darken amber eyes and tabby fur.
    let format = if output.is_srgb() {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    match skin {
        SkinSource::ProceduralVector => {
            let size = wgpu::Extent3d {
                width: RIG_TEX_SIZE,
                height: RIG_TEX_SIZE,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cat-procedural-rig-texture"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sprite-bg-vector"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: sprite_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler_linear),
                    },
                ],
            });
            (texture, bg, None)
        }
        SkinSource::ExternalSprite(atlas) => {
            let size = wgpu::Extent3d {
                width: atlas.width.max(1),
                height: atlas.height.max(1),
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cat-external-sprite-texture"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &atlas.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * atlas.width.max(1)),
                    rows_per_image: Some(atlas.height.max(1)),
                },
                size,
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sprite-bg-external"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: sprite_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler_nearest),
                    },
                ],
            });
            (texture, bg, Some(atlas.meta))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{CatCoat, CatWorld, GlobalInput, PhysicsParams};

    fn caps(modes: Vec<wgpu::CompositeAlphaMode>) -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities {
            formats: vec![
                wgpu::TextureFormat::Bgra8UnormSrgb,
                wgpu::TextureFormat::Bgra8Unorm,
            ],
            present_modes: vec![wgpu::PresentMode::Immediate, wgpu::PresentMode::Fifo],
            alpha_modes: modes,
            ..Default::default()
        }
    }

    #[test]
    fn opaque_integrated_gpu_does_not_mask_transparent_discrete_gpu() {
        use wgpu::CompositeAlphaMode::*;
        let gpus = [
            caps(vec![Opaque]),
            caps(vec![Opaque, PostMultiplied, PreMultiplied]),
        ];
        assert_eq!(
            gpus.iter().find_map(surface_options),
            Some((
                wgpu::TextureFormat::Bgra8Unorm,
                PreMultiplied,
                wgpu::PresentMode::Fifo
            ))
        );
        assert_eq!(
            surface_options(&caps(vec![Opaque, PostMultiplied]))
                .unwrap()
                .1,
            PostMultiplied
        );
    }

    #[test]
    fn unsupported_surfaces_never_become_opaque_overlays() {
        use wgpu::CompositeAlphaMode::*;
        for modes in [vec![Opaque], vec![Auto, Inherit], vec![]] {
            assert!(surface_options(&caps(modes)).is_none());
        }
        assert!(surface_options(&wgpu::SurfaceCapabilities::default()).is_none());
        let mut no_present = caps(vec![PreMultiplied]);
        no_present.present_modes.clear();
        assert!(surface_options(&no_present).is_none());
    }

    #[test]
    fn uniform_structs_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<ScreenUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<SpriteUniform>() % 16, 0);
        assert_eq!(std::mem::size_of::<DotUniform>() % 16, 0);
    }

    #[test]
    fn procedural_vector_rig_renders_all_coats_with_distinct_colors() {
        let mut rig = ProceduralCatRig::new();
        let mut world = CatWorld::new(PhysicsParams::default());
        world.push_input(GlobalInput::PointerMove { x: 200.0, y: 200.0 });
        world.step(0.016);

        let mut sums = Vec::new();
        for coat in CatCoat::ALL {
            world.coat = coat;
            let snap = world.snapshot();
            let bytes = rig.render_frame(&snap);
            assert_eq!(bytes.len(), (RIG_TEX_SIZE * RIG_TEX_SIZE * 4) as usize);
            let opaque = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 200)
                .count();
            assert!(opaque > 2500, "coat {coat:?} too small: {opaque}");
            let sum: u64 = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u64::from(p[0]) * 3 + u64::from(p[1]) * 5 + u64::from(p[2]) * 7)
                .sum();
            sums.push((coat, sum));
        }
        // 确保内置皮肤渲染结果互不相同
        for i in 0..sums.len() {
            for j in (i + 1)..sums.len() {
                assert_ne!(
                    sums[i].1, sums[j].1,
                    "coats {:?} and {:?} identical",
                    sums[i].0, sums[j].0
                );
            }
        }
    }
}
