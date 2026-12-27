// Full-screen shading pass for the procedural cat: smooths the contour from
// the field buffer, draws the paper outline and coverage, colours the fur per
// coat preset, then composites the tiny-skia facial/effect layers (front over
// body over back) and writes straight-alpha RGBA into the sprite texture.
// Mirrors `Surface::draw`, `Fur::color` and the unpremultiply in
// `ProceduralCatRig::render_scaled`.

const SIDE: u32 = 448u;
const SIDE_I: i32 = 448;
const PIXELS: f32 = 2.32; // 2 * MODEL_SCALE
const ELEV_SIN: f32 = 0.3746066;
const ELEV_COS: f32 = 0.9271839;
const CENTER: vec2<f32> = vec2<f32>(224.0, 328.0);

const PART_BODY: u32 = 0u;
const PART_HEAD: u32 = 1u;
const PART_RUFF: u32 = 2u;
const PART_EAR: u32 = 3u;
const PART_LEG0: u32 = 4u;
const PART_LEG3: u32 = 7u;
const PART_TAIL: u32 = 8u;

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

struct FieldPx {
    v: vec4<f32>,    // depth, edge, along, shadow
    parts: vec4<u32>, // part
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> field: array<FieldPx>;
@group(0) @binding(2) var fx_front: texture_2d<f32>;
@group(0) @binding(3) var fx_back: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> aux: array<vec4<f32>>;

fn soft01(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn normalize_or_zero(v: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    if (l > 0.0) {
        return v / l;
    }
    return vec3<f32>(0.0);
}

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vid: u32) -> VsOut {
    var xy = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(xy[vid], 0.0, 1.0);
    return out;
}

fn contour(idx: u32, px: FieldPx) -> f32 {
    let edge = px.v.y;
    let total = SIDE * SIDE;
    if (edge < -5.5 || edge >= 2.5 || idx < 9u * SIDE || idx >= total - 9u * SIDE) {
        return edge;
    }
    var w = array<f32, 5>(1.0, 4.0, 6.0, 4.0, 1.0);
    var avg = 0.0;
    for (var y = 0u; y < 5u; y++) {
        for (var x = 0u; x < 5u; x++) {
            let at = i32(idx) + i32(y) * 4 * SIDE_I - 8 * SIDE_I - 8 + i32(x) * 4;
            avg += w[y] * w[x] * max(field[u32(at)].v.y, -6.6);
        }
    }
    let smoothed = avg / 256.0;
    let part = px.parts.x;
    var weight = 1.0;
    if (part == PART_TAIL || part == PART_RUFF) {
        weight = 0.24;
    } else if (part == PART_EAR) {
        if (params.longhair != 0u && px.v.z > 0.85) {
            weight = 0.32;
        } else if (px.v.z < 0.12) {
            weight = 0.48;
        }
    }
    return edge + clamp((smoothed - edge) * weight, -0.85, 1.6);
}


// ---- Long-haired silver tabby (mirrors rig/surface/maine.rs) ----
const MAINE_PEARL: vec3<f32> = vec3<f32>(254.0, 249.0, 239.0);
const MAINE_MIST: vec3<f32> = vec3<f32>(224.0, 221.0, 219.0);
const MAINE_SMOKE: vec3<f32> = vec3<f32>(117.0, 111.0, 119.0);
const MAINE_CHARCOAL: vec3<f32> = vec3<f32>(67.0, 60.0, 71.0);
const EAR_BASE: vec3<f32> = vec3<f32>(15.0, 10.0, -2.0);
const SKULL: vec3<f32> = vec3<f32>(26.0, 20.0, 21.5);
const PLUME_LENGTH: f32 = 63.0;

fn band(d: f32, radius: f32, feather: f32) -> f32 {
    return soft01(0.5 + (radius - abs(d)) / feather);
}

fn ear_center(t: f32) -> vec3<f32> {
    return vec3<f32>(6.8 * t, 23.0 * t, 1.2 - 2.0 * t);
}

fn aux_mat(base: u32) -> mat3x3<f32> {
    return mat3x3<f32>(aux[base].xyz, aux[base + 1u].xyz, aux[base + 2u].xyz);
}

fn ear_fur(local: vec3<f32>, along: f32) -> vec3<f32> {
    let base = vec3<f32>(select(-EAR_BASE.x, EAR_BASE.x, local.x >= 0.0), EAR_BASE.y, EAR_BASE.z);
    let ear = select(0u, 1u, local.x < 0.0);
    let v = aux_mat(30u + ear * 3u) * (local - base);
    let t = clamp(v.y / 23.0, 0.0, 1.0);
    let x = v.x - ear_center(t).x;
    let shell = soft01((v.z + 0.45) * 0.45);
    var fur = mix(MAINE_SMOKE, MAINE_MIST, 0.65 * shell + 0.17 * t);
    let lining = soft01((8.7 - 7.7 * t * t - abs(x)) * 0.58)
        * soft01((v.y - 2.0) * 0.29)
        * soft01((23.0 - v.y) * 0.45)
        * shell;
    let pink = mix(
        vec3<f32>(216.0, 144.0, 140.0),
        vec3<f32>(255.0, 208.0, 200.0),
        soft01((v.y - 4.0) / 15.0),
    );
    fur = mix(fur, pink, lining);
    let xp = x + 1.0;
    let xm = x - 4.0;
    let fan = max(12.0 - 0.22 * xp * xp, 9.5 - 0.23 * xm * xm);
    var white = 0.0;
    if (along < 0.0) {
        white = 0.92;
    } else {
        white = shell * soft01((fan - v.y + 0.8) / 1.6);
    }
    return mix(params.base.rgb, mix(fur, MAINE_PEARL, white), soft01((v.y + 1.7) / 8.0));
}

fn silver_face(local: vec3<f32>) -> vec3<f32> {
    let base = params.base.rgb;
    let x = abs(local.x);
    let y = local.y;
    let z = local.z;
    let front = soft01((z - 1.0) * 0.12);
    var fur = mix(MAINE_MIST, base, 0.08 + 0.78 * soft01((y + 2.0) / 16.0));
    let rise = soft01((y - 5.0) / 13.0);
    let crown = band(x, 0.65 + 1.43 * rise, 1.46) * soft01((y - 4.0) / 2.8);
    let temple = band(x - 5.8 - rise * 3.4, 0.6 + 1.5 * rise, 1.65) * soft01((y - 6.4) / 3.0);
    let mark = max(crown, temple) * soft01((z + 13.0) / 13.0);
    fur = mix(fur, MAINE_CHARCOAL, mark * 0.56);
    let eye = vec2<f32>((x - 9.5) / 6.4, (y - 1.0 - 0.2 * (x - 9.5)) / 5.15);
    let rim = soft01((1.28 - length(eye)) * 4.8) * front;
    let cheek = y - 0.22 * (x - 14.0) + 0.14 * (z - 18.0);
    let line = max(band(cheek - 2.2, 1.22, 1.53), 0.68 * band(cheek + 3.8, 1.24, 1.7));
    fur = mix(fur, MAINE_SMOKE, 0.27 * band(cheek + 4.0, 3.8, 5.0) * soft01((x - 4.0) / 10.0) * front);
    fur = mix(fur, MAINE_PEARL, rim);
    fur = mix(fur, MAINE_CHARCOAL, line * soft01((x - 13.0) / 3.0) * soft01((z + 3.0) / 11.0) * 0.54);
    let bridge = x - 4.4 - y * 0.17;
    let side = band(bridge, 0.68, 2.3) * soft01((2.0 - y) / 3.0);
    let shaft = soft01((5.0 - x) / 3.5) * soft01((5.0 - y) / 10.0);
    let lower = front * soft01((y + 10.5) / 3.0);
    fur = mix(fur, vec3<f32>(151.0, 134.0, 128.0), shaft * lower);
    fur = mix(fur, MAINE_CHARCOAL, side * lower * 0.7);
    let muzzle = vec2<f32>((x - 7.0) / 8.1, (y + 10.9) / 6.7);
    let pad = soft01((1.16 - length(muzzle)) * 1.65);
    let bib = soft01((-y - 6.0) / 8.0);
    let white = max(pad, bib) * soft01((bridge + 1.8) / 3.0 + bib) * front;
    let jaw = soft01((-y - 11.0) / 8.0) * front;
    let chin = band(y + 13.7, 0.6, 2.7) * band(x, 6.0, 6.0) * front;
    let plane = mix(fur, MAINE_PEARL, white) - vec3<f32>(20.0 * jaw) - vec3<f32>(23.0 * chin);
    let bridge_lower = soft01((y + 8.0 - 0.2 * x) * 0.4) * soft01((5.0 - x) / 2.0);
    let pads = mix(MAINE_PEARL, vec3<f32>(178.0, 158.0, 152.0), bridge_lower)
        - vec3<f32>(19.0 * soft01((-y - 11.5) * 0.4));
    return mix(plane, pads, soft01((z - 19.0) / 3.0));
}

fn ruff_color(v: vec3<f32>) -> vec3<f32> {
    let x = abs(v.x);
    let y = v.y;
    let xc = min(x, 25.0);
    let bib = min(
        min(-24.0 + 0.21 * x * x, -21.0 + 0.16 * (x - 8.0) * (x - 8.0)),
        min(-18.0 + 0.13 * (x - 15.0) * (x - 15.0), -14.0 + 0.09 * (xc - 22.0) * (xc - 22.0)),
    );
    let collar = soft01((y - bib + 0.3 * v.z) / 1.8) * soft01((v.z + 7.0) / 13.0);
    let cape = soft01((x - 3.0 - v.z * 0.52) / 22.0);
    let silver = mix(MAINE_MIST, params.base.rgb, soft01((y + 22.0) / 20.0));
    let hem = soft01((-y - 22.0 + 0.5 * x) / 11.0);
    return mix(mix(MAINE_PEARL, silver, 0.41 + 0.58 * cape), MAINE_PEARL, 0.96 * collar)
        - vec3<f32>(21.0 * hem)
        + vec3<f32>(14.0 * soft01((-y - 32.0 + 0.7 * x) / 5.0));
}

fn face_and_ruff(v: vec3<f32>) -> vec3<f32> {
    let cheek = soft01((abs(v.x) - 13.0) / 9.0);
    let join = soft01((1.21 - length(v / SKULL)) * 5.0) * soft01((v.y + 16.0 - cheek * 9.0) * 0.16);
    if (join >= 1.0) {
        return silver_face(v);
    }
    if (join <= 0.0) {
        return ruff_color(v);
    }
    return mix(ruff_color(v), silver_face(v), join);
}

fn mantle(pos: vec3<f32>, height: f32) -> vec3<f32> {
    let axis = normalize_or_zero(params.chest.xyz - params.pelvis.xyz);
    let v = pos - params.pelvis.xyz;
    let along_body = dot(v, axis);
    let x = abs(dot(v, cross(params.back.xyz, axis)));
    let dorsal = max(band(x, 4.0, 3.0), band(x - 11.0 + 0.13 * along_body, 2.4, 3.0));
    let back_amt = dorsal * soft01((height - 5.0) / 10.0);
    let curve = height - 0.03 * (along_body - 12.0) * (along_body - 12.0);
    let marble = band(curve - 1.0, 2.3, 2.8) * soft01((x - 8.0) / 6.0);
    let belly = soft01((1.0 - height) / 9.0);
    return mix(
        mix(params.base.rgb, MAINE_CHARCOAL, 0.53 * max(back_amt, marble * 0.79)),
        MAINE_PEARL,
        belly,
    );
}

fn stockings(i: u32, pos: vec3<f32>) -> vec3<f32> {
    let base = 10u + i * 5u;
    let paw = aux[base].xyz;
    let shoulder = aux[base + 1u].xyz;
    let toe_dir = aux[base + 3u].xyz;
    let foot = aux[base + 4u].xyz;
    let axis = normalize_or_zero(shoulder - paw);
    let offset = pos - paw;
    let u = dot(offset, axis);
    let cross_v = dot(offset, cross(toe_dir, axis));
    let outside = select(cross_v, -cross_v, (i % 2u) == 0u);
    let h = max(u, length(offset) - 5.0);
    let sweep = h - 0.43 * outside - 0.029 * outside * outside;
    let stripe = max(
        0.74 * band(sweep - 8.4, 1.45, 2.3),
        band(sweep - 15.7 - 0.15 * outside, 2.35, 2.6),
    ) * soft01((outside + 5.3) / 8.0);
    var fur = mix(mix(MAINE_MIST, params.base.rgb, soft01(u / 17.0)), MAINE_CHARCOAL, 0.49 * stripe);
    let sock = soft01((select(9.0, 7.0, i < 2u) - h - 0.38 * outside) / 2.5);
    let toe = dot(pos - foot, toe_dir);
    let seam = band(abs(cross_v) - 1.5, 0.24, 0.8) * soft01((toe - 3.6) / 3.0) * sock;
    fur = mix(fur, MAINE_PEARL, sock) - vec3<f32>(33.0 * seam);
    let join = soft01((u - distance(paw, shoulder) + 9.0) / 10.0);
    return mix(fur, MAINE_PEARL, select(0.34 * join, 0.82 * join, i < 2u));
}

fn plume(pos: vec3<f32>, along: f32) -> vec3<f32> {
    // Interpolate between adjacent joint planes, including in a tight curl.
    let node = i32(round(along * 12.0));
    let node_p = clamp(node, 0, 12);
    let at_node = aux_mat(42u + u32(node_p) * 3u) * (pos - aux[81u + u32(node_p)].xyz);
    var i = min(node, 11);
    if (at_node.z < 0.0) {
        i = max(node - 1, 0);
    }
    let ii = u32(clamp(i, 0, 12));
    let jj = min(ii + 1u, 12u);
    let a = aux_mat(42u + ii * 3u) * (pos - aux[81u + ii].xyz);
    let b = aux_mat(42u + jj * 3u) * (pos - aux[81u + jj].xyz);
    let t = a.z / max(a.z - b.z, 0.5);
    let v = mix(a, b, clamp(t, 0.0, 1.0));
    let length_t = (f32(ii) + t) * (PLUME_LENGTH / 12.0);
    let u = (length_t - 0.25 * v.x + 0.33 * abs(v.y)) / PLUME_LENGTH;
    let dark = max(0.61 * band(u - 0.39, 0.09, 0.072), soft01((u - 0.67) / 0.075));
    return mix(params.base.rgb, MAINE_CHARCOAL, 0.08 + 0.61 * dark) + vec3<f32>(0.75 * v.y);
}

fn silver_tabby(part: u32, along: f32, local: vec3<f32>, body: f32, pos: vec3<f32>, edge: f32) -> vec3<f32> {
    var color = params.base.rgb;
    if (part == PART_EAR) {
        color = ear_fur(local, along);
    } else if (part == PART_HEAD || part == PART_RUFF) {
        color = face_and_ruff(local);
    } else if (part == PART_BODY) {
        color = mantle(pos, body);
    } else if (part >= PART_LEG0 && part <= PART_LEG3) {
        color = stockings(part - PART_LEG0, pos);
    } else if (part == PART_TAIL) {
        color = plume(pos, along);
    }
    return mix(color, MAINE_SMOKE, (1.0 - soft01(edge / 1.45)) * 0.42);
}

fn light_sample(px: FieldPx, other: FieldPx) -> vec2<f32> {
    let step = other.v.x - px.v.x;
    var slope = 0.0;
    if (px.parts.x == other.parts.x) {
        slope = soft01(other.v.y) * soft01((9.0 - abs(step)) * 0.25);
    }
    return vec2<f32>(step * slope, (1.0 - slope) * soft01((step - 0.8) * 0.15));
}

// Soft directional light across the long-haired locks.
fn coat_light(idx: u32, px: FieldPx, color: vec3<f32>) -> vec3<f32> {
    let col = idx % SIDE;
    let row = idx / SIDE;
    if (col < 6u || col >= SIDE - 6u || row < 6u || row >= SIDE - 6u) {
        return color;
    }
    let l = light_sample(px, field[idx - 6u]);
    let r = light_sample(px, field[idx + 6u]);
    let t = light_sample(px, field[idx - 6u * SIDE]);
    let b = light_sample(px, field[idx + 6u * SIDE]);
    let light = (r.x - l.x) * 1.65 + (b.x - t.x) * 2.9;
    return color * (1.0 - 0.076 * t.y - 0.039 * l.y - 0.027 * r.y)
        + vec3<f32>(0.63 * clamp(light, -15.0, 14.0));
}

fn fur_color(part: u32, along: f32, local: vec3<f32>, body: f32, pos: vec3<f32>, edge: f32) -> vec3<f32> {
    let base = params.base.rgb;
    // coat: 0 black, 1 orange, 2 tuxedo, 3 calico, 4 siamese, 5 white, 6 maine
    if (params.coat == 0u || params.coat == 5u) {
        return base;
    }
    if (params.coat == 6u) {
        return silver_tabby(part, along, local, body, pos, edge);
    }
    let white = vec3<f32>(250.0, 249.0, 245.0);
    let points = vec3<f32>(74.0, 52.0, 40.0);

    if (params.coat == 2u) {
        // Tuxedo
        if (part == PART_HEAD && local.y < -6.0 && abs(local.x) < 6.0 - local.y * 0.48 && local.z > 0.0) {
            return white;
        }
        if (part == PART_BODY && body < -5.0) {
            return white;
        }
        if (part >= PART_LEG0 && part <= PART_LEG3 && along > 0.8) {
            return white;
        }
        return base;
    }
    if (params.coat == 4u) {
        // Siamese
        if (part == PART_HEAD && local.z > 10.0) {
            return points;
        }
        if (part == PART_EAR || part == PART_TAIL) {
            return points;
        }
        if (part >= PART_LEG0 && part <= PART_LEG3 && along > 0.65) {
            return points;
        }
        return base;
    }
    if (params.coat == 3u) {
        // Calico
        let dark = vec3<f32>(44.0, 38.0, 46.0);
        let ginger = vec3<f32>(236.0, 139.0, 50.0);
        if ((part == PART_EAR || part == PART_HEAD) && local.x < -4.0 && local.y > 0.0) {
            return ginger;
        }
        if ((part == PART_EAR || part == PART_HEAD) && local.x > 5.0 && local.y > 4.0) {
            return dark;
        }
        if (part == PART_TAIL || part == PART_LEG3) {
            return dark;
        }
        if (part == PART_BODY && distance(pos, params.pelvis.xyz) < 17.0) {
            return ginger;
        }
        return base;
    }
    if (params.coat == 1u) {
        // Orange tabby
        var amount = 0.0;
        if (part == PART_HEAD) {
            let x = abs(local.x);
            let brow = min(x, abs(x - 7.0));
            let forehead = soft01((2.15 - brow) * 1.4)
                * soft01((local.y - 9.0) * 0.25)
                * soft01((local.z + 2.0) * 0.25)
                * (1.0 - params.spinner_alpha);
            let rear_x = 10.6 - 0.09 * local.y;
            var rear = 0.0;
            if (x < 4.0) {
                rear = soft01((2.45 - x) * 1.1)
                    * soft01((local.y - 2.0) * 0.22)
                    * soft01((-local.z - 3.0) * 0.22);
            } else {
                rear = soft01((2.25 - abs(x - rear_x)) * 1.1)
                    * soft01((local.y - 5.0) * 0.2)
                    * soft01((-local.z - 5.0) * 0.22);
            }
            let cheek = local.y - 0.39 * local.z + 4.3;
            let whiskers = soft01((1.75 - abs(abs(cheek) - 2.45)) * 1.2)
                * soft01((x - 19.5) * 0.65)
                * soft01((local.z + 1.0) * 0.32);
            amount = max(forehead, max(rear, whiskers));
        } else if (part == PART_BODY) {
            for (var i = 0u; i < 5u; i++) {
                let center = aux[i * 2u].xyz;
                let width = aux[i * 2u].w;
                let tangent = aux[i * 2u + 1u].xyz;
                let extent = aux[i * 2u + 1u].w;
                let offset = pos - center;
                let along_band = abs(dot(offset, tangent));
                if (along_band > width + 0.25) {
                    continue;
                }
                let height = dot(normalize_or_zero(offset), params.back.xyz);
                let taper = sqrt(soft01((height - extent) * 1.5));
                let ink = soft01((width * taper - along_band) * 1.9 + 0.5) * soft01(taper * 4.0);
                amount = max(amount, ink);
            }
        } else if (part >= PART_LEG0 && part <= PART_LEG3) {
            let i = part - PART_LEG0;
            let paw = aux[10u + i * 5u].xyz;
            let shoulder = aux[10u + i * 5u + 1u].xyz;
            let anchor = aux[10u + i * 5u + 2u].xyz;
            let limb_len = distance(paw, shoulder);
            let u = dot(pos - paw, normalize_or_zero(shoulder - paw));
            amount = soft01(1.55 - abs(abs(u - 6.5) - 2.6))
                * soft01((limb_len - 7.0) / 6.0)
                * soft01(dot(pos - paw, normalize_or_zero(shoulder - anchor)) / 4.0);
        } else if (part == PART_TAIL) {
            let segment = along * 12.0;
            let x = segment - 2.5;
            let band = x - 2.2 * floor(x / 2.2);
            let band_dist = min(band, 2.2 - band);
            if (segment > 10.6 || (segment > 1.8 && band_dist < 0.4)) {
                amount = 1.0;
            }
        }
        return mix(base, vec3<f32>(197.0, 95.0, 20.0), amount);
    }
    return base;
}

@fragment
fn fs_shade(in: VsOut) -> @location(0) vec4<f32> {
    let i = i32(in.pos.x);
    let j = i32(in.pos.y);
    let idx = u32(j) * SIDE + u32(i);
    let px = field[idx];
    let edge = contour(idx, px);
    let border = clamp((edge + 3.1) * PIXELS + 0.5, 0.0, 1.0);
    var rgb = vec3<f32>(0.0);
    if (border > 0.0) {
        let coverage = clamp(edge * PIXELS + 0.5, 0.0, 1.0);
        rgb = vec3<f32>(246.0, 246.0, 243.0);
        if (coverage > 0.0) {
            let xy = vec2<f32>(f32(i), f32(j));
            let q = (xy + vec2<f32>(0.5) - CENTER) / PIXELS;
            let depth = px.v.x;
            let pos = vec3<f32>(
                q.x,
                depth * ELEV_SIN - q.y * ELEV_COS,
                q.y * ELEV_SIN + depth * ELEV_COS,
            );
            let rel = pos - params.head.xyz;
            let local = params.head_inv_c0.xyz * rel.x
                + params.head_inv_c1.xyz * rel.y
                + params.head_inv_c2.xyz * rel.z;
            let body = dot(pos - params.pelvis.xyz, params.back.xyz);
            var fur = fur_color(px.parts.x, px.v.z, local, body, pos, px.v.y);
            if (params.longhair != 0u) {
                fur = coat_light(idx, px, fur);
            }
            if (edge > 0.7 && idx >= SIDE && idx + SIDE < SIDE * SIDE) {
                var rim = 0.0;
                let pixel_part = px.parts.x;
                for (var k = 0u; k < 4u; k++) {
                    var other = idx - 1u;
                    if (k == 1u) {
                        other = idx + 1u;
                    } else if (k == 2u) {
                        other = idx - SIDE;
                    } else if (k == 3u) {
                        other = idx + SIDE;
                    }
                    let o = field[other];
                    let pair = (pixel_part == PART_HEAD && o.parts.x == PART_EAR)
                        || (pixel_part == PART_EAR && o.parts.x == PART_HEAD);
                    if (o.parts.x != pixel_part && o.v.y > 0.0 && !pair) {
                        rim = max(rim, soft01((depth - o.v.x - 3.0) / 8.0));
                    }
                }
                let rim_weight = select(0.95, 0.14, params.longhair != 0u);
                fur = mix(fur, params.rim.xyz, rim * rim_weight);
            }
            rgb = mix(vec3<f32>(246.0, 246.0, 243.0), fur, coverage);
        }
        rgb = rgb * border;
    }
    let alpha = border + px.v.w * (1.0 - border);
    // `rgb` is in 0..255 units; the render target expects 0..1.
    let body = vec4<f32>(rgb / 255.0, alpha);

    // Premultiplied layers: front over (body over back).
    let front = textureLoad(fx_front, vec2<i32>(i, j), 0);
    let back = textureLoad(fx_back, vec2<i32>(i, j), 0);
    let over_back = vec4<f32>(
        body.rgb + back.rgb * (1.0 - body.a),
        body.a + back.a * (1.0 - body.a),
    );
    let out_p = vec4<f32>(
        front.rgb + over_back.rgb * (1.0 - front.a),
        front.a + over_back.a * (1.0 - front.a),
    );
    if (out_p.a <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return vec4<f32>(out_p.rgb / out_p.a, out_p.a);
}
