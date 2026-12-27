//! GPU compute path for the procedural cat surface.
//!
//! The CPU still samples the pose, solves the skeleton, emits the ellipsoid
//! instances and paints the tiny-skia facial marks and effects (into separate
//! front/back layers). The per-pixel depth/edge field, floor shadows, contour
//! smoothing, paper outline, fur colouring and the final layer composite all
//! run on the GPU into the renderer's sprite texture.
use super::surface::{BallGpu, ShadowGpu, fur_gpu};
use super::*;
use cat_core::CatCoat;
use tiny_skia::{Color, Pixmap};

const MAX_BALLS: usize = 512;
const MAX_SHADOWS: usize = 512;
const WORKGROUP: u32 = 8;

/// Uniform block shared by `rig_field.wgsl` and `rig_shade.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ParamsGpu {
    ball_count: u32,
    shadow_count: u32,
    longhair: u32,
    coat: u32,
    base: [f32; 4],
    rim: [f32; 4],
    head: [f32; 4],
    pelvis: [f32; 4],
    back: [f32; 4],
    chest: [f32; 4],
    spinner_alpha: f32,
    shadow_alpha: f32,
    pad0: f32,
    pad1: f32,
    head_inv_c0: [f32; 4],
    head_inv_c1: [f32; 4],
    head_inv_c2: [f32; 4],
}

/// Coat codes shared with `fur_color` in `rig_shade.wgsl`.
fn coat_code(coat: CatCoat) -> u32 {
    match coat {
        CatCoat::Black => 0,
        CatCoat::Orange => 1,
        CatCoat::Tuxedo => 2,
        CatCoat::Calico => 3,
        CatCoat::Siamese => 4,
        CatCoat::White => 5,
        CatCoat::MaineCoon => 6,
    }
}

pub(crate) struct GpuCatRig {
    animator: Animator,
    surface: Surface,
    front: Pixmap,
    back: Pixmap,

    params_buf: wgpu::Buffer,
    ball_buf: wgpu::Buffer,
    shadow_buf: wgpu::Buffer,
    aux_buf: wgpu::Buffer,

    compute_bg: wgpu::BindGroup,
    compute_pipeline: wgpu::ComputePipeline,
    shade_bg: wgpu::BindGroup,
    shade_pipeline: wgpu::RenderPipeline,

    fx_front: wgpu::Texture,
    fx_back: wgpu::Texture,
    /// Regions last uploaded to each effect texture, so a layer that becomes
    /// empty clears its previous pixels.
    front_uploaded: Option<[i32; 4]>,
    back_uploaded: Option<[i32; 4]>,
    target: wgpu::TextureView,
}

/// Bounding box `[x0, y0, x1, y1)` of nonzero alpha texels in a pixmap.
fn alpha_rect(pixmap: &Pixmap) -> Option<[i32; 4]> {
    let side = RIG_TEX_SIZE as usize;
    let mut rect: Option<[i32; 4]> = None;
    for (i, px) in pixmap.data().as_chunks::<4>().0.iter().enumerate() {
        if px[3] == 0 {
            continue;
        }
        let x = (i % side) as i32;
        let y = (i / side) as i32;
        rect = Some(match rect {
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)],
            None => [x, y, x + 1, y + 1],
        });
    }
    rect
}

/// Smallest rect covering both inputs.
fn union_rect(a: Option<[i32; 4]>, b: Option<[i32; 4]>) -> Option<[i32; 4]> {
    match (a, b) {
        (Some([ax0, ay0, ax1, ay1]), Some([bx0, by0, bx1, by1])) => {
            Some([ax0.min(bx0), ay0.min(by0), ax1.max(bx1), ay1.max(by1)])
        }
        (Some(r), None) | (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

fn upload_region(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[u8], rect: [i32; 4]) {
    let [x0, y0, x1, y1] = rect;
    let width = (x1 - x0) as u32;
    let height = (y1 - y0) as u32;
    if width == 0 || height == 0 {
        return;
    }
    let offset = ((y0 as usize) * RIG_TEX_SIZE as usize + x0 as usize) * 4;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: x0 as u32,
                y: y0 as u32,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        &data[offset..],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * RIG_TEX_SIZE),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

impl GpuCatRig {
    pub(crate) fn new(device: &wgpu::Device, target: wgpu::TextureView) -> Result<Self, String> {
        let limits = device.limits();
        let field_bytes = RIG_TEX_SIZE as u64 * RIG_TEX_SIZE as u64 * 32;
        if limits.max_storage_buffers_per_shader_stage < 4
            || limits.max_compute_workgroup_size_x < WORKGROUP
            || limits.max_compute_workgroup_size_y < WORKGROUP
            || u64::from(limits.max_storage_buffer_binding_size) < field_bytes
        {
            return Err("GPU does not support compute shaders for the cat rig".into());
        }

        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-params"),
            size: std::mem::size_of::<ParamsGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ball_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-balls"),
            size: (MAX_BALLS * std::mem::size_of::<BallGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-shadows"),
            size: (MAX_SHADOWS * std::mem::size_of::<ShadowGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let aux_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-aux"),
            size: (94 * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let field_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-field"),
            size: field_bytes,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });

        let storage = |read_only: bool| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let compute_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cat-rig-compute-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: uniform,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: storage(true),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: storage(true),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: storage(false),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: storage(true),
                    count: None,
                },
            ],
        });
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let shade_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cat-rig-shade-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: uniform,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: storage(true),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: storage(true),
                    count: None,
                },
            ],
        });

        let fx_desc = |label: &'static str| wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: RIG_TEX_SIZE,
                height: RIG_TEX_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };
        let fx_front = device.create_texture(&fx_desc("cat-rig-fx-front"));
        let fx_back = device.create_texture(&fx_desc("cat-rig-fx-back"));
        let fx_front_view = fx_front.create_view(&wgpu::TextureViewDescriptor::default());
        let fx_back_view = fx_back.create_view(&wgpu::TextureViewDescriptor::default());

        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let field_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cat-rig-field-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../rig_field.wgsl").into()),
        });
        let shade_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cat-rig-shade-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../rig_shade.wgsl").into()),
        });
        let compute_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cat-rig-compute-layout"),
            bind_group_layouts: &[&compute_bgl],
            push_constant_ranges: &[],
        });
        let compute_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cat-rig-field"),
            layout: Some(&compute_layout),
            module: &field_shader,
            entry_point: Some("cs_field"),
            compilation_options: Default::default(),
            cache: None,
        });
        let shade_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cat-rig-shade-layout"),
            bind_group_layouts: &[&shade_bgl],
            push_constant_ranges: &[],
        });
        let shade_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cat-rig-shade"),
            layout: Some(&shade_layout),
            vertex: wgpu::VertexState {
                module: &shade_shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shade_shader,
                entry_point: Some("fs_shade"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        if let Some(err) = pollster::block_on(device.pop_error_scope()) {
            return Err(format!("GPU cat rig pipeline error: {err}"));
        }

        let compute_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cat-rig-compute-bg"),
            layout: &compute_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: ball_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: shadow_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: field_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: aux_buf.as_entire_binding(),
                },
            ],
        });
        let shade_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cat-rig-shade-bg"),
            layout: &shade_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: field_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&fx_front_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&fx_back_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: aux_buf.as_entire_binding(),
                },
            ],
        });

        let front = Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE)
            .ok_or_else(|| "could not allocate effect layer".to_owned())?;
        let back = Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE)
            .ok_or_else(|| "could not allocate effect layer".to_owned())?;

        Ok(Self {
            animator: Animator::default(),
            surface: Surface::new(),
            front,
            back,
            params_buf,
            ball_buf,
            shadow_buf,
            aux_buf,
            compute_bg,
            compute_pipeline,
            shade_bg,
            shade_pipeline,
            fx_front,
            fx_back,
            front_uploaded: None,
            back_uploaded: None,
            target,
        })
    }

    pub(crate) fn reset_motion(&mut self) {
        self.animator = Animator::default();
    }

    /// Render one frame into the bound sprite texture and return its nonzero
    /// alpha bounds (conservative: union of ellipsoid/shadow boxes and effects).
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        state: &RenderState,
        scale: f32,
    ) -> Frame {
        let p = self.animator.update(state, scale);
        let bones = Skeleton::solve(&p, state.coat);
        self.surface.collect(&bones, &p, state.coat);
        self.front.fill(Color::TRANSPARENT);
        self.back.fill(Color::TRANSPARENT);
        effects::draw_layers(
            &mut self.front,
            &mut self.back,
            &self.surface,
            &bones,
            &p,
            state.coat,
        );

        let fur = fur_gpu(&bones, state.coat, &p);
        let ball_count = self.surface.balls.len().min(MAX_BALLS);
        let shadow_count = self.surface.shadows.len().min(MAX_SHADOWS);
        let params = ParamsGpu {
            ball_count: ball_count as u32,
            shadow_count: shadow_count as u32,
            longhair: u32::from(state.coat == CatCoat::MaineCoon),
            coat: coat_code(state.coat),
            base: [fur.base.x, fur.base.y, fur.base.z, 1.0],
            rim: [fur.rim.x, fur.rim.y, fur.rim.z, 1.0],
            head: [fur.head.x, fur.head.y, fur.head.z, 0.0],
            pelvis: [fur.pelvis.x, fur.pelvis.y, fur.pelvis.z, 0.0],
            back: [fur.back.x, fur.back.y, fur.back.z, 0.0],
            chest: [fur.chest.x, fur.chest.y, fur.chest.z, 0.0],
            spinner_alpha: fur.spinner_alpha,
            shadow_alpha: p.shadow.alpha,
            pad0: 0.0,
            pad1: 0.0,
            head_inv_c0: [
                fur.head_inverse.x_axis.x,
                fur.head_inverse.x_axis.y,
                fur.head_inverse.x_axis.z,
                0.0,
            ],
            head_inv_c1: [
                fur.head_inverse.y_axis.x,
                fur.head_inverse.y_axis.y,
                fur.head_inverse.y_axis.z,
                0.0,
            ],
            head_inv_c2: [
                fur.head_inverse.z_axis.x,
                fur.head_inverse.z_axis.y,
                fur.head_inverse.z_axis.z,
                0.0,
            ],
        };
        queue.write_buffer(&self.params_buf, 0, bytemuck::bytes_of(&params));
        if ball_count > 0 {
            queue.write_buffer(
                &self.ball_buf,
                0,
                bytemuck::cast_slice(&self.surface.balls[..ball_count]),
            );
        }
        if shadow_count > 0 {
            queue.write_buffer(
                &self.shadow_buf,
                0,
                bytemuck::cast_slice(&self.surface.shadows[..shadow_count]),
            );
        }
        queue.write_buffer(&self.aux_buf, 0, bytemuck::cast_slice(&fur.aux));
        // Only upload the painted region of each effect layer, covering the
        // previous upload so shrinking or vanishing marks are cleared with
        // the freshly cleared pixmap's zeros.
        let front_rect = alpha_rect(&self.front);
        let back_rect = alpha_rect(&self.back);
        if let Some(rect) = union_rect(front_rect, self.front_uploaded) {
            upload_region(queue, &self.fx_front, self.front.data(), rect);
        }
        if let Some(rect) = union_rect(back_rect, self.back_uploaded) {
            upload_region(queue, &self.fx_back, self.back.data(), rect);
        }
        self.front_uploaded = front_rect;
        self.back_uploaded = back_rect;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("cat-rig-encoder"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cat-rig-field-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.compute_pipeline);
            pass.set_bind_group(0, &self.compute_bg, &[]);
            let groups = RIG_TEX_SIZE.div_ceil(WORKGROUP);
            pass.dispatch_workgroups(groups, groups, 1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cat-rig-shade-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target,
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
            pass.set_pipeline(&self.shade_pipeline);
            pass.set_bind_group(0, &self.shade_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit(std::iter::once(encoder.finish()));
        self.frame_bounds(front_rect, back_rect)
    }

    fn frame_bounds(&self, front_rect: Option<[i32; 4]>, back_rect: Option<[i32; 4]>) -> Frame {
        let side = RIG_TEX_SIZE as i32;
        let mut first = [side; 2];
        let mut end = [0; 2];
        let mut include = |rect: [i32; 4]| {
            let [x0, y0, x1, y1] = rect;
            if x1 > x0 && y1 > y0 {
                first[0] = first[0].min(x0);
                first[1] = first[1].min(y0);
                end[0] = end[0].max(x1);
                end[1] = end[1].max(y1);
            }
        };
        for ball in &self.surface.balls {
            include([ball.x0, ball.y0, ball.x1, ball.y1]);
        }
        for shadow in &self.surface.shadows {
            include([shadow.x0, shadow.y0, shadow.x1, shadow.y1]);
        }
        if let Some(rect) = front_rect {
            include(rect);
        }
        if let Some(rect) = back_rect {
            include(rect);
        }
        drop(include);
        Frame::Rig {
            first: [first[0] as usize, first[1] as usize],
            end: [end[0] as usize, end[1] as usize],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{CatWorld, GlobalInput, PhysicsParams};

    fn gpu_pixels(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Vec<u8> {
        let bytes_per_row = 4 * RIG_TEX_SIZE;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cat-rig-readback"),
            size: (bytes_per_row * RIG_TEX_SIZE) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(RIG_TEX_SIZE),
                },
            },
            wgpu::Extent3d {
                width: RIG_TEX_SIZE,
                height: RIG_TEX_SIZE,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().to_vec();
        data
    }

    #[test]
    fn gpu_surface_matches_cpu_reference() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let Some(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: None,
            }))
        else {
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("cat-rig-test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: Default::default(),
            },
            None,
        )) else {
            return;
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cat-rig-test-target"),
            size: wgpu::Extent3d {
                width: RIG_TEX_SIZE,
                height: RIG_TEX_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut gpu_rig = GpuCatRig::new(&device, view).expect("gpu rig");

        let mut world = CatWorld::new(PhysicsParams::default());
        world.push_input(GlobalInput::PointerMove { x: 200.0, y: 200.0 });
        for _ in 0..20 {
            world.step(1.0 / 60.0);
        }
        for coat in CatCoat::ALL {
            world.coat = coat;
            let snap = world.snapshot();
            let mut cpu_rig = ProceduralCatRig::new();
            let cpu = cpu_rig.render_frame(&snap).to_vec();
            gpu_rig.reset_motion();
            let _ = gpu_rig.render(&device, &queue, &snap, 1.0);
            let gpu = gpu_pixels(&device, &queue, &target);
            let mut sum = 0u64;
            let mut max = 0i32;
            let mut over = 0usize;
            let mut opaque = 0usize;
            for (c, g) in cpu.as_chunks::<4>().0.iter().zip(gpu.as_chunks::<4>().0) {
                let ca = i32::from(c[3]);
                let ga = i32::from(g[3]);
                if ca > 0 || ga > 0 {
                    opaque += 1;
                }
                // Compare premultiplied channels to avoid amplifying the
                // 8-bit unpremultiply rounding of nearly transparent pixels.
                let mut pixel_over = false;
                for k in 0..3 {
                    let cp = (i32::from(c[k]) * ca + 127) / 255;
                    let gp = (i32::from(g[k]) * ga + 127) / 255;
                    let d = (cp - gp).abs();
                    sum += d as u64;
                    max = max.max(d);
                    if d > 12 {
                        pixel_over = true;
                    }
                }
                let da = (ca - ga).abs();
                sum += da as u64;
                max = max.max(da);
                if da > 12 {
                    pixel_over = true;
                }
                if pixel_over {
                    over += 1;
                }
            }
            let mean = sum as f32 / (RIG_TEX_SIZE * RIG_TEX_SIZE * 4) as f32;
            assert!(opaque > 1000, "{coat:?}: too few pixels ({opaque})");
            assert!(
                mean < 1.0,
                "{coat:?}: mean premultiplied diff {mean} (max {max})"
            );
            assert!(
                over * 200 < (RIG_TEX_SIZE * RIG_TEX_SIZE) as usize,
                "{coat:?}: {over} pixels differ by more than 12 (max {max})"
            );
        }
    }

    #[test]
    fn gpu_clears_previously_painted_effect_pixels() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let Some(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: None,
            }))
        else {
            return;
        };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("cat-rig-test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: Default::default(),
            },
            None,
        )) else {
            return;
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cat-rig-test-target"),
            size: wgpu::Extent3d {
                width: RIG_TEX_SIZE,
                height: RIG_TEX_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut gpu_rig = GpuCatRig::new(&device, view).expect("gpu rig");
        let mut cpu_rig = ProceduralCatRig::new();

        let mut world = CatWorld::new(PhysicsParams::default());
        world.coat = CatCoat::Black;
        world.push_input(GlobalInput::PointerMove { x: 200.0, y: 200.0 });
        for _ in 0..20 {
            world.step(1.0 / 60.0);
        }
        let mut state = world.snapshot();
        let mut frames = Vec::new();
        let mut cpu = Vec::new();
        // Stars orbiting the head, then a plain idle frame: the orbit marks
        // move far from where they were, so stale effect pixels would show.
        for (action, progress) in [(CatAction::SpinFall, 0.74), (CatAction::Idle, 0.0)] {
            state.action = action;
            state.action_progress = progress;
            state.total_time += 0.016;
            let _ = gpu_rig.render(&device, &queue, &state, 1.0);
            frames.push(gpu_pixels(&device, &queue, &target));
            cpu = cpu_rig.render_frame(&state).to_vec();
        }
        let gpu = &frames[1];
        let mut diff = 0usize;
        for (c, g) in cpu.as_chunks::<4>().0.iter().zip(gpu.as_chunks::<4>().0) {
            let ca = i32::from(c[3]);
            let ga = i32::from(g[3]);
            let da = (ca - ga).abs();
            let mut bad = da > 24;
            for k in 0..3 {
                let cp = (i32::from(c[k]) * ca + 127) / 255;
                let gp = (i32::from(g[k]) * ga + 127) / 255;
                bad |= (cp - gp).abs() > 24;
            }
            if bad {
                diff += 1;
            }
        }
        assert!(
            diff * 100 < (RIG_TEX_SIZE * RIG_TEX_SIZE) as usize,
            "{diff} pixels still differ after the effect layer shrank"
        );
    }
}
