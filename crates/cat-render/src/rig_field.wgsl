// Per-pixel implicit surface field for the procedural cat: evaluates every
// recorded ellipsoid inside its bounding box, keeps the nearest surface and
// the signed edge distance, then accumulates the projected floor shadows.
// Mirrors `Surface::ellipsoid` and `Surface::shadow` in rig/surface.rs.

const SIDE: u32 = 448u;
const PIXELS: f32 = 2.32; // 2 * MODEL_SCALE
const ELEV_SIN: f32 = 0.3746066;

struct Params {
    ball_count: u32,
    shadow_count: u32,
    longhair: u32,
    coat: u32,
    base: vec4<f32>,
    rim: vec4<f32>,
    head: vec4<f32>,
    pelvis: vec4<f32>,
    back: vec4<f32>,
    chest: vec4<f32>,
    spinner_alpha: f32,
    shadow_alpha: f32,
    pad0: f32,
    pad1: f32,
    head_inv_c0: vec4<f32>,
    head_inv_c1: vec4<f32>,
    head_inv_c2: vec4<f32>,
};

struct Ball {
    c: vec2<f32>,
    inv0: vec2<f32>,
    inv1: vec2<f32>,
    slope: vec2<f32>,
    chord: f32,
    depth: f32,
    far_edge: f32,
    along: f32,
    part: u32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

struct Shadow {
    c: vec2<f32>,
    r: f32,
    fade: f32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
};

struct FieldPx {
    v: vec4<f32>,    // depth, edge, along, shadow
    parts: vec4<u32>, // part
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> balls: array<Ball>;
@group(0) @binding(2) var<storage, read> shadows: array<Shadow>;
@group(0) @binding(3) var<storage, read_write> field: array<FieldPx>;
@group(0) @binding(4) var<storage, read> aux: array<vec4<f32>>;

fn soft01(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

@compute @workgroup_size(8, 8)
fn cs_field(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    let j = gid.y;
    if (i >= SIDE || j >= SIDE) {
        return;
    }
    let ii = i32(i);
    let jj = i32(j);
    let p = vec2<f32>(f32(i), f32(j));
    var depth = -1e4;
    var edge = -1e4;
    var part = 0u;
    var along = 0.0;

    for (var k = 0u; k < params.ball_count; k++) {
        let ball = balls[k];
        if (ii < ball.x0 || ii >= ball.x1 || jj < ball.y0 || jj >= ball.y1) {
            continue;
        }
        let d = (p - ball.c) / PIXELS;
        let grad = ball.inv0 * d.x + ball.inv1 * d.y;
        let norm = dot(grad, d);
        var e = ball.far_edge;
        if (norm >= 1e-5) {
            e = (1.0 - sqrt(norm)) * sqrt(norm / dot(grad, grad));
        }
        let first_hit = params.longhair != 0u && edge < 0.0 && e >= 0.0;
        edge = max(edge, e);
        if (e < -2.0 || (params.longhair != 0u && edge >= 0.0 && e < 0.0)) {
            continue;
        }
        let surface_depth = ball.depth + dot(ball.slope, d) + ball.chord * sqrt(max(0.0, 1.0 - norm));
        if (first_hit || surface_depth > depth) {
            depth = surface_depth;
            part = ball.part;
            along = ball.along;
        }
    }

    var shadow = 0.0;
    for (var k = 0u; k < params.shadow_count; k++) {
        let s = shadows[k];
        if (ii < s.x0 || ii >= s.x1 || jj < s.y0 || jj >= s.y1) {
            continue;
        }
        let dx = (p.x - s.c.x) / PIXELS;
        let dy = (p.y - s.c.y) / (PIXELS * ELEV_SIN);
        let dist = sqrt(dx * dx + dy * dy);
        let opacity = soft01(0.5 + (s.r - dist) / (2.0 * s.fade)) * 0.16 * params.shadow_alpha;
        shadow = max(shadow, opacity);
    }

    field[j * SIDE + i] = FieldPx(
        vec4<f32>(depth, edge, along, shadow),
        vec4<u32>(part, 0u, 0u, 0u),
    );
}
