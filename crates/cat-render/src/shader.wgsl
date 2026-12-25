struct ScreenUniform {
    viewport_logical: vec2<f32>,
    premultiplied: u32,
    _pad: u32,
}

struct SpriteUniform {
    center_logical: vec2<f32>,
    size_logical: vec2<f32>,
    uv_rect: vec4<f32>, // (u0, v0, u1, v1)
    flip_x: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

struct DotUniform {
    center_logical: vec2<f32>,
    radius: f32,
    stroke_width: f32,
    fill_rgba: vec4<f32>,
    stroke_rgba: vec4<f32>,
    scale_factor: f32,
    premultiplied: u32,
    // mode: 0 = 高对比度白芯黑边, 1 = cat-cursor-xi 柔和三层同心定位环, 2 = 点击扩散涟漪
    style_mode: u32,
    alpha: f32,
}

@group(0) @binding(0)
var<uniform> screen: ScreenUniform;

@group(1) @binding(0)
var<uniform> sprite: SpriteUniform;
@group(1) @binding(1)
var sprite_tex: texture_2d<f32>;
@group(1) @binding(2)
var sprite_sampler: sampler;

@group(2) @binding(0)
var<uniform> dot: DotUniform;

struct SpriteVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn logical_to_ndc(pos: vec2<f32>) -> vec2<f32> {
    let vp = max(screen.viewport_logical, vec2<f32>(1.0, 1.0));
    let nx = (pos.x / vp.x) * 2.0 - 1.0;
    let ny = 1.0 - (pos.y / vp.y) * 2.0;
    return vec2<f32>(nx, ny);
}

@vertex
fn vs_sprite(@builtin(vertex_index) vid: u32) -> SpriteVsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(-0.5, -0.5),
        vec2<f32>( 0.5, -0.5),
        vec2<f32>(-0.5,  0.5),
        vec2<f32>( 0.5,  0.5),
    );
    var uvs = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
    );

    let corner = corners[vid];
    let local_uv = uvs[vid];
    let pos_logical = sprite.center_logical + corner * sprite.size_logical;
    let u_t = select(local_uv.x, 1.0 - local_uv.x, sprite.flip_x != 0u);
    let uv = vec2<f32>(
        mix(sprite.uv_rect.x, sprite.uv_rect.z, u_t),
        mix(sprite.uv_rect.y, sprite.uv_rect.w, local_uv.y),
    );

    var out: SpriteVsOut;
    out.clip_pos = vec4<f32>(logical_to_ndc(pos_logical), 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_sprite(in: SpriteVsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(sprite_tex, sprite_sampler, in.uv);
    if texel.a <= 0.001 {
        discard;
    }
    if screen.premultiplied != 0u {
        return vec4<f32>(texel.rgb * texel.a, texel.a);
    }
    return texel;
}

struct DotVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_logical: vec2<f32>,
}

@vertex
fn vs_dot(@builtin(vertex_index) vid: u32) -> DotVsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
    );
    let half_extent = select(dot.radius, dot.radius * 1.875, dot.style_mode == 1u) + dot.stroke_width + 2.0;
    let local = corners[vid] * half_extent;
    let pos_logical = dot.center_logical + local;

    var out: DotVsOut;
    out.clip_pos = vec4<f32>(logical_to_ndc(pos_logical), 0.0, 1.0);
    out.local_logical = local;
    return out;
}

@fragment
fn fs_dot(in: DotVsOut) -> @location(0) vec4<f32> {
    let dist = length(in.local_logical);
    let aa = max(0.75 / max(dot.scale_factor, 1.0), fwidth(dist));

    // 模式 1：cat-cursor-xi 柔和三层同心定位球（落后时淡入，不刺眼）
    if dot.style_mode == 1u {
        let r_outer = dot.radius * 1.875;
        let r_mid = dot.radius * 1.5;
        let r_inner = dot.radius * 1.125;
        let c1 = (1.0 - smoothstep(r_outer - aa, r_outer + aa, dist)) * 0.10 * dot.alpha;
        let c2 = (1.0 - smoothstep(r_mid - aa, r_mid + aa, dist)) * 0.18 * dot.alpha;
        let c3 = (1.0 - smoothstep(r_inner - aa, r_inner + aa, dist)) * 0.32 * dot.alpha;
        let a = 1.0 - (1.0 - c1) * (1.0 - c2) * (1.0 - c3);
        if a <= 0.002 {
            discard;
        }
        let col = vec3<f32>(0.24, 0.24, 0.23);
        if dot.premultiplied != 0u {
            return vec4<f32>(col * a, a);
        }
        return vec4<f32>(col, a);
    }

    // 模式 2：点击地面柔和扩散涟漪环
    if dot.style_mode == 2u {
        // Project the impact onto the same 22° floor as the paws.
        let ground = in.local_logical / vec2<f32>(1.0, 0.3746066);
        let d = length(ground);
        let slope = max(length(ground / vec2<f32>(1.0, 0.3746066)) / max(d, 0.001), 1.0);
        let sd = (d - dot.radius) / slope;
        let edge = dot.stroke_width * 0.5;
        let ring = 1.0 - smoothstep(edge - aa, edge + aa, abs(sd));
        let fill = (1.0 - smoothstep(-aa, aa, sd)) * (1.0 - ring) * dot.fill_rgba.a;
        let a = (fill + ring) * dot.alpha;
        if a <= 0.002 {
            discard;
        }
        let col = (dot.fill_rgba.rgb * fill + dot.stroke_rgba.rgb * ring) / (fill + ring);
        if dot.premultiplied != 0u {
            return vec4<f32>(col * a, a);
        }
        return vec4<f32>(col, a);
    }

    // 模式 0：常驻高对比度白芯 + 黑色抗锯齿描边
    let outer_edge = dot.radius + dot.stroke_width;
    let outer_cov = 1.0 - smoothstep(outer_edge - aa, outer_edge + aa, dist);
    if outer_cov <= 0.001 {
        discard;
    }
    let inner_cov = 1.0 - smoothstep(dot.radius - aa, dot.radius + aa, dist);
    let fill_a = dot.fill_rgba.a * inner_cov * dot.alpha;
    let stroke_a = dot.stroke_rgba.a * max(outer_cov - inner_cov, 0.0) * dot.alpha;
    let total_a = clamp(fill_a + stroke_a, 0.0, 1.0);
    if total_a <= 0.001 {
        discard;
    }

    let premul_rgb = dot.fill_rgba.rgb * fill_a + dot.stroke_rgba.rgb * stroke_a;
    if dot.premultiplied != 0u {
        return vec4<f32>(premul_rgb, total_a);
    }
    return vec4<f32>(premul_rgb / total_a, total_a);
}
