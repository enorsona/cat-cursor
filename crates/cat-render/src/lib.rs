mod cel;
pub use cel::{CelModel, CelRig};
#[cfg(target_os = "macos")]
mod desktop;
mod footprints;
#[cfg(target_os = "macos")]
pub use desktop::DisplayView;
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

use crate::footprints::{Trail, TrailGpu};
use crate::rig::{GpuCatRig, ProceduralCatRig, RIG_TEX_SIZE};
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
    const MAX_DIMENSION: u32 = 8192;

    fn valid_dimensions(width: u32, height: u32) -> bool {
        (1..=Self::MAX_DIMENSION).contains(&width)
            && (1..=Self::MAX_DIMENSION).contains(&height)
            && u64::from(width) * u64::from(height) <= 16 * 1024 * 1024
    }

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
        use image::ImageDecoder;
        // Read dimensions from the same decoder we will consume, before
        // allocating a frame for a user-supplied skin.
        let read = || -> image::ImageResult<image::DynamicImage> {
            let mut input = image::ImageReader::open(png_path)?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(Self::MAX_DIMENSION);
            limits.max_image_height = Some(Self::MAX_DIMENSION);
            limits.max_alloc = Some(160 * 1024 * 1024);
            input.limits(limits);
            let decoder = input.into_decoder()?;
            let (width, height) = decoder.dimensions();
            if !Self::valid_dimensions(width, height) {
                return Err(image::ImageError::Limits(
                    image::error::LimitError::from_kind(
                        image::error::LimitErrorKind::DimensionError,
                    ),
                ));
            }
            image::DynamicImage::from_decoder(decoder)
        };
        let img = read()
            .map_err(|e| {
                tr_format!(
                    "无法加载精灵图 {}: {e}",
                    "スプライトシート {} を読み込めませんでした: {e}",
                    "Could not load sprite sheet {}: {e}",
                    png_path.display()
                )
            })?
            .into_rgba8();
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
                let meta = if ext == "json" {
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
                };
                let (w, h) = (meta.sheet_width, meta.sheet_height);
                if (w, h) != (width, height) {
                    return Err(tr_format!(
                        "精灵图配置 {} 声明的尺寸为 {w}×{h}，实际 PNG 尺寸为 {width}×{height}",
                        "設定 {} のサイズは {w}×{h} ですが、PNG の実際のサイズは {width}×{height} です",
                        "Sprite metadata {} specifies {w}×{h}, but the PNG is {width}×{height}",
                        path.display()
                    ));
                }
                meta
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

/// 内置矢量、外部 PNG 精灵图或三渲二模型。
#[derive(Debug, Clone)]
pub enum SkinSource {
    ProceduralVector,
    ExternalSprite(Box<SkinAtlas>),
    Cel(Box<CelModel>),
}

enum RenderSkin {
    Builtin,
    Atlas(SpriteSheetMeta),
    Cel(Box<CelRig>),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    viewport_logical: [f32; 2],
    premultiplied: u32,
    scale_factor: f32,
    origin_logical: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct SpriteUniform {
    center_logical: [f32; 2],
    size_logical: [f32; 2],
    uv_rect: [f32; 4],
    flip_x: u32,
    opacity: f32,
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
    _pad: [u32; 2],
    style_mode: u32,
    alpha: f32,
}

/// 100% 跨平台 wgpu 透明叠加渲染器（实时 3D 骨骼矢量贴纸猫 + 智能/高对比度 SDF 定位圆点 + 点击涟漪）
pub struct CatRenderer<'window> {
    surface: wgpu::Surface<'window>,
    #[cfg(target_os = "macos")]
    desktop: desktop::Desktop<'window>,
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
    trail: Trail,
    trail_gpu: Option<TrailGpu>,

    dot_buf: wgpu::Buffer,
    dot_bind_group: wgpu::BindGroup,
    ripples: [(wgpu::Buffer, wgpu::BindGroup); 4],
    dot_pipeline: wgpu::RenderPipeline,

    rig: ProceduralCatRig,
    /// GPU compute path for the built-in vector skin; `None` falls back to
    /// the CPU rasterizer (external sprites, cel models, or no compute GPU).
    gpu_rig: Option<GpuCatRig>,
    safe_area: SafeArea,
    skin: RenderSkin,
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
) -> Result<
    (
        wgpu::Adapter,
        wgpu::Device,
        wgpu::Queue,
        wgpu::SurfaceConfiguration,
    ),
    String,
> {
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
        // Prefer limits that allow storage buffers and compute shaders for the
        // GPU cat rig; fall back to WebGL2-level limits (CPU path only).
        let request = |device_limits: wgpu::Limits| {
            pollster::block_on(adapter.request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("cat-cursor-device"),
                    required_features: wgpu::Features::empty(),
                    required_limits: device_limits,
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            ))
        };
        let created = request(wgpu::Limits::downlevel_defaults().using_resolution(limits.clone()))
            .or_else(|_| {
                request(wgpu::Limits::downlevel_webgl2_defaults().using_resolution(limits))
            });
        match created {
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
                return Ok((adapter, device, queue, config));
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
        let (_adapter, device, queue, config) =
            transparent_device(instance, &surface, width_px, height_px)?;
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
        let sprite_buf = sprite_buffer(&device);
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

        let (sprite_texture, sprite_bind_group, skin) = create_skin_resources(
            &device,
            &queue,
            &sprite_bind_group_layout,
            &sprite_buf,
            (&sprite_sampler_linear, &sprite_sampler_nearest),
            format,
            load_skin(),
        );
        let gpu_rig =
            if matches!(skin, RenderSkin::Builtin) && std::env::var_os("CAT_RIG_CPU").is_none() {
                let target = sprite_texture.create_view(&wgpu::TextureViewDescriptor::default());
                match GpuCatRig::new(&device, target) {
                    Ok(rig) => Some(rig),
                    Err(err) => {
                        warn!(%err, "{}", tr!(
                            "GPU 矢量渲染不可用，回退到 CPU 光栅化",
                            "GPU ベクター描画を使用できないため、CPU ラスタライズに戻します",
                            "GPU vector rendering unavailable, falling back to CPU rasterization"
                        ));
                        None
                    }
                }
            } else {
                None
            };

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
            #[cfg(target_os = "macos")]
            desktop: desktop::Desktop::new(instance.clone(), _adapter),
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
            trail: Trail::default(),
            trail_gpu: None,
            dot_buf,
            dot_bind_group,
            ripples,
            dot_pipeline,
            rig: ProceduralCatRig::new(),
            gpu_rig,
            safe_area: SafeArea::default(),
            skin,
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
        if let Some(gpu) = self.gpu_rig.as_mut() {
            gpu.reset_motion();
        }
        self.safe_area.reset_motion();
        self.trail = Trail::default();
    }

    pub fn reload_skin(&mut self, skin: SkinSource) {
        let (tex, bg, skin) = create_skin_resources(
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
        self.gpu_rig =
            if matches!(skin, RenderSkin::Builtin) && std::env::var_os("CAT_RIG_CPU").is_none() {
                let target = self
                    .sprite_texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                match GpuCatRig::new(&self.device, target) {
                    Ok(rig) => Some(rig),
                    Err(err) => {
                        warn!(%err, "{}", tr!(
                            "GPU 矢量渲染不可用，回退到 CPU 光栅化",
                            "GPU ベクター描画を使用できないため、CPU ラスタライズに戻します",
                            "GPU vector rendering unavailable, falling back to CPU rasterization"
                        ));
                        None
                    }
                }
            } else {
                None
            };
        self.reset_motion();
        self.skin = skin;
    }

    pub fn viewport_logical(&self) -> (f32, f32) {
        (
            self.config.width as f32 / self.scale_factor,
            self.config.height as f32 / self.scale_factor,
        )
    }

    fn upload_screen_uniform(&self) {
        let (vw, vh) = self.viewport_logical();
        self.upload_view([0.; 2], [vw, vh], self.scale_factor);
    }

    fn upload_view(&self, origin: [f32; 2], viewport: [f32; 2], scale_factor: f32) {
        let u = ScreenUniform {
            viewport_logical: viewport,
            premultiplied: u32::from(self.premultiplied),
            scale_factor,
            origin_logical: origin,
            _pad: [0.; 2],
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
        #[cfg(not(target_os = "macos"))]
        let frame = self.surface.get_current_texture()?;
        let scale = if cat_scale.is_finite() {
            cat_scale.clamp(0.35, 3.0)
        } else {
            1.0
        };
        let mut sprite_u = SpriteUniform::zeroed();
        if state.has_cursor && state.show_cat {
            sprite_u.opacity = 1.;
            let bounds = if let RenderSkin::Atlas(meta) = &self.skin {
                let uv = meta.resolve_state(state);
                sprite_u.uv_rect = [uv.u0, uv.v0, uv.u1, uv.v1];
                sprite_u.flip_x = u32::from(uv.flip_x);
                Frame::External {
                    width: meta.frame_width,
                    height: meta.frame_height,
                }
            } else if let Some(gpu) = self.gpu_rig.as_mut() {
                // GPU path: the compute + shade passes write the sprite
                // texture directly; no CPU rasterization or texture upload.
                sprite_u.uv_rect = [0.0, 0.0, 1.0, 1.0];
                gpu.render(&self.device, &self.queue, state, scale)
            } else {
                let (rgba, bounds) = if let RenderSkin::Cel(cel) = &mut self.skin {
                    cel.render(state, false)
                } else {
                    self.rig.render_scaled(state, scale)
                };
                write_sprite(&self.queue, &self.sprite_texture, rgba);
                sprite_u.uv_rect = [0.0, 0.0, 1.0, 1.0];
                bounds
            };
            (sprite_u.center_logical, sprite_u.size_logical) =
                self.safe_area
                    .place(self.viewport_logical(), state, scale, bounds);
            self.queue
                .write_buffer(&self.sprite_buf, 0, bytemuck::bytes_of(&sprite_u));
            if let RenderSkin::Cel(cel) = &self.skin
                && cel.footprints()
            {
                self.trail.update(
                    state,
                    sprite_u.center_logical,
                    sprite_u.size_logical,
                    |left, phase| cel.foot_contact(left, phase, state),
                );
                if self.trail.len() > 0 {
                    let gpu = self.trail_gpu.get_or_insert_with(|| {
                        TrailGpu::new(
                            &self.device,
                            &self.queue,
                            &self.sprite_bind_group_layout,
                            &self.sprite_sampler_linear,
                            self.config.format,
                        )
                    });
                    gpu.upload(&self.queue, &self.trail);
                }
            }
        } else {
            self.trail = Trail::default();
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
            _pad: [0; 2],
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
                _pad: [0; 2],
                style_mode: 2,
                alpha: fade,
            };
            self.queue
                .write_buffer(buf, 0, bytemuck::bytes_of(&ripple_u));
        }

        #[cfg(target_os = "macos")]
        return self.present_desktop(state, &sprite_u, &dot_u, scale);
        #[cfg(not(target_os = "macos"))]
        {
            self.present(frame, Some(state));
            Ok(())
        }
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
                    if let Some(gpu) = &self.trail_gpu
                        && self.trail.len() > 0
                    {
                        pass.set_bind_group(1, &gpu.group, &[]);
                        pass.draw(0..4, 0..gpu.instances);
                        pass.set_bind_group(1, &self.sprite_bind_group, &[]);
                    }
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

fn sprite_buffer(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sprite-uniform"),
        size: std::mem::size_of::<[SpriteUniform; footprints::CAPACITY]>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn sprite_texture(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    output: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> (wgpu::Texture, wgpu::BindGroup) {
    // Native overlays commonly expose non-sRGB surfaces. Match the input
    // transfer function so the shader does not darken amber eyes and tabby fur.
    // The texture itself stays non-sRGB Unorm so the GPU rig can render
    // sRGB-valued bytes into it; the bind group samples through an sRGB view
    // when the surface expects one (same result as an sRGB texture format).
    let sample_format = if output.is_srgb() {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cat-sprite-texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("cat-sprite-view"),
        format: Some(sample_format),
        ..Default::default()
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sprite-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    (texture, group)
}

fn write_sprite(queue: &wgpu::Queue, texture: &wgpu::Texture, rgba: &[u8]) {
    queue.write_texture(
        texture.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * texture.width()),
            rows_per_image: Some(texture.height()),
        },
        texture.size(),
    );
}

fn create_skin_resources(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sprite_buf: &wgpu::Buffer,
    (sampler_linear, sampler_nearest): (&wgpu::Sampler, &wgpu::Sampler),
    output: wgpu::TextureFormat,
    skin: SkinSource,
) -> (wgpu::Texture, wgpu::BindGroup, RenderSkin) {
    let rig = || {
        sprite_texture(
            device,
            layout,
            sprite_buf,
            sampler_linear,
            output,
            (RIG_TEX_SIZE, RIG_TEX_SIZE),
        )
    };
    let ((texture, group), active) = match skin {
        SkinSource::ProceduralVector => (rig(), RenderSkin::Builtin),
        SkinSource::Cel(model) => (rig(), RenderSkin::Cel(Box::new(CelRig::new(*model)))),
        SkinSource::ExternalSprite(atlas) => {
            let sprite = sprite_texture(
                device,
                layout,
                sprite_buf,
                sampler_nearest,
                output,
                (atlas.width.max(1), atlas.height.max(1)),
            );
            write_sprite(queue, &sprite.0, &atlas.rgba);
            (sprite, RenderSkin::Atlas(atlas.meta))
        }
    };
    (texture, group, active)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_limits_apply_to_each_axis_and_to_the_total_pixel_count() {
        for (width, height) in [(8192, 2048), (2048, 8192), (4096, 4096)] {
            assert!(SkinAtlas::valid_dimensions(width, height));
        }
        for (width, height) in [(8193, 1), (1, 8193), (4096, 4097), (8192, 2049), (0, 1)] {
            assert!(!SkinAtlas::valid_dimensions(width, height));
        }
    }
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
