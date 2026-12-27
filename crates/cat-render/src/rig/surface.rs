//! Orthographic surface buffer. A projected ellipsoid gives both the visible
//! depth and distance to the silhouette. This lets paws pass in front of the
//! face and the tail wrap around the body without switching draw order.
use super::*;
mod maine;
use glam::{Mat2, Vec3Swizzles};

const SIDE: usize = RIG_TEX_SIZE as usize;
const OUTLINE: f32 = 3.1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Body,
    Head,
    Ruff,
    Ear,
    Leg(usize),
    Tail,
}

impl Part {
    /// Part code shared with the GPU shaders.
    fn index(self) -> u32 {
        match self {
            Part::Body => 0,
            Part::Head => 1,
            Part::Ruff => 2,
            Part::Ear => 3,
            Part::Leg(i) => 4 + i as u32,
            Part::Tail => 8,
        }
    }
}

/// Screen-space ellipsoid parameters, recorded once per ball for the GPU field
/// pass. Matches the `Ball` struct in `rig_field.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct BallGpu {
    pub c: [f32; 2],
    pub inv0: [f32; 2],
    pub inv1: [f32; 2],
    pub slope: [f32; 2],
    pub chord: f32,
    pub depth: f32,
    pub far_edge: f32,
    pub along: f32,
    pub part: u32,
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub pad0: u32,
    pub pad1: u32,
    pub pad2: u32,
}

/// Screen-space floor shadow, recorded for the GPU field pass.
/// Matches the `Shadow` struct in `rig_field.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ShadowGpu {
    pub c: [f32; 2],
    pub r: f32,
    pub fade: f32,
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

#[derive(Clone, Copy)]
struct Pixel {
    depth: f32,
    edge: f32,
    part: Part,
    along: f32,
    shadow: f32,
}

const EMPTY: Pixel = Pixel {
    depth: -1e4,
    edge: -1e4,
    part: Part::Body,
    along: 0.,
    shadow: 0.,
};

pub(super) struct Surface {
    field: Vec<Pixel>,
    longhair: bool,
    /// When set, `ellipsoid`/`shadow` only record GPU parameters and the
    /// per-pixel `field` is computed by the GPU instead of the CPU.
    gpu: bool,
    pub(super) balls: Vec<BallGpu>,
    pub(super) shadows: Vec<ShadowGpu>,
}

impl Surface {
    pub(super) fn visible(&self, at: Vec3, on_head: bool) -> bool {
        if self.gpu {
            return self.probe(at, on_head);
        }
        let point = screen(at);
        let index = point.y as usize * SIDE + point.x as usize;
        self.field
            .get(index)
            .is_some_and(|px| (on_head && px.part == Part::Head) || px.depth < project(at).z + 0.5)
    }

    /// Evaluate the surface field at one texel from the recorded balls,
    /// mirroring `ellipsoid` for a single pixel. Used by facial decals when
    /// the field lives only on the GPU.
    fn probe(&self, at: Vec3, on_head: bool) -> bool {
        let point = screen(at);
        let index = point.y as usize * SIDE + point.x as usize;
        if index >= SIDE * SIDE {
            return false;
        }
        let ix = (index % SIDE) as i32;
        let iy = (index / SIDE) as i32;
        let mut depth = -1e4f32;
        let mut edge = -1e4f32;
        let mut part = Part::Body;
        for ball in &self.balls {
            if ix < ball.x0 || ix >= ball.x1 || iy < ball.y0 || iy >= ball.y1 {
                continue;
            }
            let d = vec2(
                (ix as f32 - ball.c[0]) / PIXELS,
                (iy as f32 - ball.c[1]) / PIXELS,
            );
            let grad = vec2(ball.inv0[0], ball.inv0[1]) * d.x
                + vec2(ball.inv1[0], ball.inv1[1]) * d.y;
            let norm = grad.dot(d);
            let e = if norm < 1e-5 {
                ball.far_edge
            } else {
                (1. - norm.sqrt()) * (norm / grad.length_squared()).sqrt()
            };
            let first_hit = self.longhair && edge < 0. && e >= 0.;
            edge = edge.max(e);
            if e < -2. || (self.longhair && edge >= 0. && e < 0.) {
                continue;
            }
            let near = ball.depth
                + ball.slope[0] * d.x
                + ball.slope[1] * d.y
                + ball.chord * (1. - norm).max(0.).sqrt();
            if first_hit || near > depth {
                depth = near;
                part = match ball.part {
                    1 => Part::Head,
                    2 => Part::Ruff,
                    3 => Part::Ear,
                    4..=7 => Part::Leg((ball.part - 4) as usize),
                    8 => Part::Tail,
                    _ => Part::Body,
                };
            }
        }
        (on_head && part == Part::Head) || depth < project(at).z + 0.5
    }

    pub(super) fn new() -> Self {
        Self {
            field: vec![EMPTY; SIDE * SIDE],
            longhair: false,
            gpu: false,
            balls: Vec::new(),
            shadows: Vec::new(),
        }
    }

    fn span(center: f32, half: f32) -> std::ops::Range<usize> {
        (center - half) as usize..((center + half).ceil() as usize).min(SIDE)
    }

    fn ellipsoid(&mut self, center: Vec3, axes: Mat3, part: Part, along: f32) {
        // If v is a point on the unit sphere, the projected surface is
        // M v. Solve its first two rows for the nearest point on the ray,
        // then advance toward the viewer by the remaining chord length.
        let m = Mat3::from_cols(
            project(axes.x_axis),
            project(axes.y_axis),
            project(axes.z_axis),
        );
        let x = m.row(0);
        let y = m.row(1);
        let z = m.row(2);
        let metric = Mat2::from_cols(vec2(x.dot(x), x.dot(y)), vec2(x.dot(y), y.dot(y)));
        let inv = metric.inverse();
        let slope = inv * vec2(z.dot(x), z.dot(y));
        let chord = (z - x * slope.x - y * slope.y).length();
        let c = screen(center) - Vec2::splat(0.5);
        let extent = (vec2(x.length(), y.length()) + OUTLINE + 3.5) * PIXELS;
        let depth = project(center).z;
        let far_edge = extent.min_element() / PIXELS - 6.6;
        let start = Self::span(c.x, extent.x);
        let rows = Self::span(c.y, extent.y);
        if self.gpu {
            self.balls.push(BallGpu {
                c: [c.x, c.y],
                inv0: [inv.x_axis.x, inv.x_axis.y],
                inv1: [inv.y_axis.x, inv.y_axis.y],
                slope: [slope.x, slope.y],
                chord,
                depth,
                far_edge,
                along,
                part: part.index(),
                x0: start.start as i32,
                y0: rows.start as i32,
                x1: start.end as i32,
                y1: rows.end as i32,
                pad0: 0,
                pad1: 0,
                pad2: 0,
            });
            return;
        }
        for j in rows {
            let dy = (j as f32 - c.y) / PIXELS;
            for i in start.clone() {
                let d = vec2((i as f32 - c.x) / PIXELS, dy);
                let grad = inv * d;
                let norm = grad.dot(d);
                let edge = if norm < 1e-5 {
                    far_edge
                } else {
                    (1. - norm.sqrt()) * (norm / grad.length_squared()).sqrt()
                };
                let pixel = &mut self.field[j * SIDE + i];
                let first_hit = self.longhair && pixel.edge < 0. && edge >= 0.;
                pixel.edge = pixel.edge.max(edge);
                // Transparent padding around tiny locks can otherwise take
                // the depth of a visible surface behind them.
                if edge < -2. || (self.longhair && pixel.edge >= 0. && edge < 0.) {
                    continue;
                }
                let near = depth + slope.dot(d) + chord * (1. - norm).max(0.).sqrt();
                if first_hit || near > pixel.depth {
                    pixel.depth = near;
                    pixel.part = part;
                    pixel.along = along;
                }
            }
        }
    }

    fn shadow(&mut self, p: Vec3, radius: f32, pose: &Pose) {
        let ground = vec2(pose.root.x, pose.root.z);
        let scale = pose.shadow.scale;
        let at = ground + (p.xz() - ground) * scale;
        let c = screen(vec3(at.x, 0., at.y));
        let fade = 3. + p.y.max(0.) * 0.12;
        let r = radius * scale;
        let extent = (r + fade) * PIXELS;
        let start = Self::span(c.x, extent);
        let rows = Self::span(c.y, extent * ELEV_SIN);
        if self.gpu {
            self.shadows.push(ShadowGpu {
                c: [c.x, c.y],
                r,
                fade,
                x0: start.start as i32,
                y0: rows.start as i32,
                x1: start.end as i32,
                y1: rows.end as i32,
            });
            return;
        }
        for j in rows {
            let y = (j as f32 - c.y) / (PIXELS * ELEV_SIN);
            for i in start.clone() {
                let x = (i as f32 - c.x) / PIXELS;
                let opacity = smooth(0.5 + (r - (x * x + y * y).sqrt()) / (2. * fade))
                    * 0.16
                    * pose.shadow.alpha;
                let pixel = &mut self.field[j * SIDE + i];
                pixel.shadow = pixel.shadow.max(opacity);
            }
        }
    }

    fn shapes(&mut self, ink: &Fur<'_>) {
        let (b, p, coat) = (ink.b, ink.p, ink.coat);
        let distance = b.chest.distance(b.pelvis);
        let spine = b.spine_control();
        let mut girth = (28. / distance.max(8.)).sqrt().sqrt().clamp(0.93, 1.13);
        if self.longhair {
            girth *= 1.1;
        }
        let rump = (14.8 + 4.2 * b.upright) * girth;
        let chest = (14.6 + 1.8 * b.upright) * girth;
        let mut ball = |center: Vec3, radius: f32, part: Part, along: f32| {
            self.ellipsoid(
                center,
                Mat3::from_diagonal(Vec3::splat(radius)),
                part,
                along,
            );
            self.shadow(center, radius, p);
        };
        let curve =
            |a: Vec3, ctl: Vec3, end: Vec3, t: f32| a.lerp(ctl, t).lerp(ctl.lerp(end, t), t);
        for n in 0..=9 {
            let t = n as f32 / 9.;
            ball(
                curve(b.pelvis, spine, b.chest, t),
                rump + (chest - rump) * t,
                Part::Body,
                t,
            );
        }
        for n in 1..=6 {
            let t = n as f32 / 6.;
            ball(
                curve(b.chest, b.neck, b.head, t),
                chest + (10.6 + 2. * b.upright - chest) * t.sqrt(),
                Part::Body,
                1. + t,
            );
        }
        // When sitting or curled up, the underside rests on the floor
        // between tucked paws. Do not bridge separate strides or a jump.
        let tuck = smooth((24. - p.pelvis.y) / 7.) * (1. - smooth((p.root.roll.abs() - 0.2) / 0.4));
        if tuck > 0.01 && p.root.pitch.abs() < 0.3 {
            for (i, j) in [(0, 1), (2, 3), (0, 2), (1, 3)] {
                let a = b.legs[i].foot;
                let c = b.legs[j].foot;
                let y = a.y.max(c.y) - p.root.y;
                if y < 8. {
                    for n in 1..6 {
                        ball(a.lerp(c, n as f32 / 6.), 5.2 * tuck, Part::Body, 0.);
                    }
                }
            }
        }
        for (i, leg) in b.legs.iter().enumerate() {
            let ctl = leg.knee * 1.7 - (leg.shoulder + leg.paw) * 0.35;
            let shoulder = if i < 2 { 7.4 } else { 8.6 + 3.4 * b.upright };
            let knee = if i < 2 { 6.4 } else { 7.2 + 2.3 * b.upright };
            for n in 0..=12 {
                let t = n as f32 / 12.;
                let radius = shoulder * (1. - t).powi(2) + 2. * knee * t * (1. - t) + 5.1 * t * t;
                ball(
                    curve(leg.shoulder, ctl, leg.paw, t),
                    radius,
                    Part::Leg(i),
                    t,
                );
            }
        }
        for (i, segment) in b.tail.windows(2).enumerate() {
            let start = tail_radius(i, coat);
            let end = tail_radius(i + 1, coat);
            for n in 0..=3 {
                let t = n as f32 / 3.;
                ball(
                    segment[0].lerp(segment[1], t),
                    start + (end - start) * t,
                    Part::Tail,
                    (i as f32 + t) / 12.,
                );
            }
        }
        for (i, leg) in b.legs.iter().enumerate() {
            let x = Vec3::Y.cross(leg.toe_dir).normalize_or(Vec3::X);
            let y = leg.toe_dir.cross(x).normalize_or(Vec3::Y);
            self.ellipsoid(
                leg.foot,
                Mat3::from_cols(x * 5.2, y * 4.5, leg.toe_dir * 7.),
                Part::Leg(i),
                1.,
            );
            self.shadow(leg.foot, 6., p);
        }
        self.ellipsoid(
            b.head,
            b.head_axes * Mat3::from_diagonal(SKULL),
            Part::Head,
            0.,
        );
        self.shadow(b.head, 19., p);
        if let Some(frame) = &ink.longhair {
            self.long_coat(b, frame, p.mouth);
            return;
        }
        // Taper the ears from thick bases into soft points. Distribute
        // flex along their length so a flick doesn't open a seam at the base.
        for (i, ear) in p.ears.iter().enumerate() {
            let sign = if i == 0 { 1. } else { -1. };
            let base = vec3(15. * sign, 13., -2.);
            for j in 0..=14 {
                let t = j as f32 / 14.;
                let bend = smooth(1. - t * 0.86);
                let rot = rotation(0., -ear.pitch * bend, -ear.splay * sign * bend);
                let at = base + rot * vec3((0.5 - t) * sign, 27. - 27. * t, -0.5 + 2. * t);
                let width = 1.9 + 10. * (1. - (1. - t).powf(1.65));
                let radii = vec3(width, 2.0 + width * 0.46, 0.85 * width);
                self.ellipsoid(
                    b.head + b.head_axes * at,
                    b.head_axes * rot * Mat3::from_diagonal(radii),
                    Part::Ear,
                    t,
                );
            }
        }
    }

    // Smooth the silhouette rather than blurring the final image. At 2×
    // resolution a sparse Gaussian on the distance field fills pinches at
    // the ear bases, knees and neck without softening the markings.
    fn contour(&self, i: usize) -> f32 {
        let px = self.field[i];
        if !(-5.5..2.5).contains(&px.edge) || i < 9 * SIDE || i >= self.field.len() - 9 * SIDE {
            return px.edge;
        }
        let mut avg = 0.;
        let weights = [1., 4., 6., 4., 1.];
        for (y, wy) in weights.iter().enumerate() {
            let at = i + y * 4 * SIDE - 8 * SIDE - 8;
            for (x, wx) in weights.iter().enumerate() {
                avg += wy * wx * self.field[at + x * 4].edge.max(-6.6);
            }
        }
        let smooth = avg / 256.;
        let weight = match px.part {
            Part::Tail | Part::Ruff => 0.24,
            Part::Ear if self.longhair && px.along > 0.85 => 0.32,
            Part::Ear if px.along < 0.12 => 0.48,
            _ => 1.,
        };
        px.edge + ((smooth - px.edge) * weight).clamp(-0.85, 1.6)
    }

    /// Record the ellipsoids and floor shadows for the GPU field pass without
    /// rasterizing them on the CPU. The recorded balls are also used by
    /// `visible` for facial decal occlusion tests.
    pub(super) fn collect(&mut self, b: &Skeleton, p: &Pose, coat: CatCoat) {
        self.gpu = true;
        let ink = Fur::new(b, coat, p);
        self.longhair = ink.longhair.is_some();
        self.balls.clear();
        self.shadows.clear();
        self.shapes(&ink);
    }

    pub(super) fn draw(&mut self, out: &mut Pixmap, b: &Skeleton, p: &Pose, coat: CatCoat) {
        self.gpu = false;
        self.field.fill(EMPTY);
        let ink = Fur::new(b, coat, p);
        self.longhair = ink.longhair.is_some();
        self.shapes(&ink);
        for (index, rgba) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let pixel = self.field[index];
            let edge = self.contour(index);
            let border = ((edge + OUTLINE) * PIXELS + 0.5).clamp(0., 1.);
            if border == 0. {
                rgba.copy_from_slice(&[0, 0, 0, (pixel.shadow * 255.) as u8]);
                continue;
            }
            let coverage = (edge * PIXELS + 0.5).clamp(0., 1.);
            let mut rgb = vec3(246., 246., 243.);
            if coverage > 0. {
                let xy = vec2((index % SIDE) as f32, (index / SIDE) as f32);
                let q = (xy + 0.5 - CENTER) / PIXELS;
                let pos = vec3(
                    q.x,
                    pixel.depth * ELEV_SIN - q.y * ELEV_COS,
                    q.y * ELEV_SIN + pixel.depth * ELEV_COS,
                );
                let mut fur = ink.color(pixel, pos);
                if self.longhair {
                    fur = self.coat_light(index, pixel, fur);
                }
                // Only draw a fine seam at a real occlusion, never around
                // every individual bone or where two surfaces merge.
                if edge > 0.7 && index >= SIDE && index + SIDE < self.field.len() {
                    let mut rim: f32 = 0.;
                    for k in [index - 1, index + 1, index - SIDE, index + SIDE] {
                        let other = self.field[k];
                        if other.part != pixel.part
                            && other.edge > 0.
                            && !matches!(
                                (pixel.part, other.part),
                                (Part::Head, Part::Ear) | (Part::Ear, Part::Head)
                            )
                        {
                            rim = rim.max(smooth((pixel.depth - other.depth - 3.) / 8.));
                        }
                    }
                    fur = fur.lerp(ink.rim, rim * if self.longhair { 0.14 } else { 0.95 });
                }
                rgb = rgb.lerp(fur, coverage);
            }
            rgb *= border;
            rgba.copy_from_slice(&[
                rgb.x as u8,
                rgb.y as u8,
                rgb.z as u8,
                ((border + pixel.shadow * (1. - border)) * 255.) as u8,
            ]);
        }
    }
}

// Anchor each band to a cross section of the same curved spine that
// shapes the torso. A uniform screen-space pattern bunches up during rolls.
struct Band {
    center: Vec3,
    tangent: Vec3,
    width: f32,
    extent: f32,
}

impl Band {
    fn along_spine(b: &Skeleton) -> [Self; 5] {
        let bend = b.spine_control();
        std::array::from_fn(|i| {
            let t = i as f32 * 0.25 - 0.01;
            let a = b.pelvis.lerp(bend, t);
            let c = bend.lerp(b.chest, t);
            Self {
                center: a.lerp(c, t),
                tangent: (c - a).normalize_or_zero(),
                width: if i == 0 || i == 4 { 1.9 } else { 2.1 },
                extent: if i % 2 == 0 { 0.08 } else { -0.36 },
            }
        })
    }

    fn ink(&self, pos: Vec3, back: Vec3) -> f32 {
        let offset = pos - self.center;
        let along = offset.dot(self.tangent).abs();
        if along > self.width + 0.25 {
            return 0.;
        }
        let height = offset.normalize_or_zero().dot(back);
        let taper = smooth((height - self.extent) * 1.5).sqrt();
        smooth((self.width * taper - along) * 1.9 + 0.5) * smooth(taper * 4.)
    }
}

impl Skeleton {
    fn spine_control(&self) -> Vec3 {
        let distance = self.chest.distance(self.pelvis);
        (self.pelvis + self.chest) * 0.5
            + self.back * (1.5 + (28. - distance) * 0.35).clamp(-2., 7.)
    }
}

struct Fur<'a> {
    b: &'a Skeleton,
    p: &'a Pose,
    head_inverse: Mat3,
    longhair: Option<maine::CoatSpace>,
    bands: [Band; 5],
    coat: CatCoat,
    base: Vec3,
    rim: Vec3,
}

impl<'a> Fur<'a> {
    fn new(b: &'a Skeleton, coat: CatCoat, p: &'a Pose) -> Self {
        let (base, rim) = match coat {
            CatCoat::Black => (Vec3::splat(5.), Vec3::splat(65.)),
            CatCoat::MaineCoon => (vec3(178., 173., 180.), vec3(71., 64., 63.)),
            CatCoat::Orange => (vec3(238., 142., 53.), vec3(180., 82., 15.)),
            CatCoat::Tuxedo => (vec3(24., 27., 34.), vec3(72., 78., 92.)),
            CatCoat::Calico => (vec3(252., 247., 238.), vec3(214., 202., 184.)),
            CatCoat::Siamese => (vec3(243., 231., 211.), vec3(183., 161., 140.)),
            CatCoat::White => (vec3(250., 249., 246.), vec3(213., 206., 192.)),
        };
        Self {
            b,
            p,
            coat,
            base,
            rim,
            head_inverse: b.head_axes.inverse(),
            longhair: (coat == CatCoat::MaineCoon).then(|| maine::CoatSpace::new(b, p)),
            bands: Band::along_spine(b),
        }
    }

    fn color(&self, pixel: Pixel, pos: Vec3) -> Vec3 {
        let b = self.b;
        let local = self.head_inverse * (pos - b.head);
        let body = (pos - b.pelvis).dot(b.back);
        let white = vec3(250., 249., 245.);
        let points = vec3(74., 52., 40.);
        match self.coat {
            CatCoat::Black | CatCoat::White => self.base,
            CatCoat::MaineCoon => {
                self.silver_tabby(self.longhair.as_ref().unwrap(), pixel, pos, local, body)
            }
            CatCoat::Tuxedo => match pixel.part {
                Part::Head
                    if local.y < -6. && local.x.abs() < 6. - local.y * 0.48 && local.z > 0. =>
                {
                    white
                }
                Part::Body if body < -5. => white,
                Part::Leg(_) if pixel.along > 0.8 => white,
                _ => self.base,
            },
            CatCoat::Siamese => match pixel.part {
                Part::Head if local.z > 10. => points,
                Part::Ear | Part::Tail => points,
                Part::Leg(_) if pixel.along > 0.65 => points,
                _ => self.base,
            },
            CatCoat::Calico => match pixel.part {
                Part::Ear | Part::Head if local.x < -4. && local.y > 0. => vec3(236., 139., 50.),
                Part::Ear | Part::Head if local.x > 5. && local.y > 4. => vec3(44., 38., 46.),
                Part::Tail | Part::Leg(3) => vec3(44., 38., 46.),
                Part::Body if pos.distance(b.pelvis) < 17. => vec3(236., 139., 50.),
                _ => self.base,
            },
            CatCoat::Orange => {
                let stripe = vec3(197., 95., 20.);
                let amount = match pixel.part {
                    Part::Head => {
                        let x = local.x.abs();
                        let brow = x.min((x - 7.).abs());
                        let forehead = smooth((2.15 - brow) * 1.4)
                            * smooth((local.y - 9.) * 0.25)
                            * smooth((local.z + 2.) * 0.25)
                            * (1. - self.p.spinner.alpha);
                        // The stripe on the back of the head widens near
                        // the crown and does not disappear with the face.
                        let rear_x = 10.6 - 0.09 * local.y;
                        let rear = if x < 4. {
                            smooth((2.45 - x) * 1.1)
                                * smooth((local.y - 2.) * 0.22)
                                * smooth((-local.z - 3.) * 0.22)
                        } else {
                            smooth((2.25 - (x - rear_x).abs()) * 1.1)
                                * smooth((local.y - 5.) * 0.2)
                                * smooth((-local.z - 5.) * 0.22)
                        };
                        let cheek = local.y - 0.39 * local.z + 4.3;
                        let whiskers = smooth((1.75 - (cheek.abs() - 2.45).abs()) * 1.2)
                            * smooth((x - 19.5) * 0.65)
                            * smooth((local.z + 1.) * 0.32);
                        forehead.max(rear).max(whiskers)
                    }
                    Part::Body => self
                        .bands
                        .iter()
                        .map(|band| band.ink(pos, b.back))
                        .fold(0., f32::max),
                    Part::Leg(i) => {
                        let limb = &b.legs[i];
                        let length = limb.paw.distance(limb.shoulder);
                        let u =
                            (pos - limb.paw).dot((limb.shoulder - limb.paw).normalize_or_zero());
                        smooth(1.55 - ((u - 6.5).abs() - 2.6).abs())
                            * smooth((length - 7.) / 6.)
                            * smooth(
                                (pos - limb.paw).dot(
                                    (limb.shoulder
                                        - b.chest.lerp(b.pelvis, if i < 2 { 0. } else { 1. }))
                                    .normalize_or_zero(),
                                ) / 4.,
                            )
                    }
                    Part::Tail => {
                        let segment = pixel.along * 12.;
                        let band = (segment - 2.5).rem_euclid(2.2);
                        if segment > 10.6 || (segment > 1.8 && band.min(2.2 - band) < 0.4) {
                            1.
                        } else {
                            0.
                        }
                    }
                    Part::Ear | Part::Ruff => 0.,
                };
                self.base.lerp(stripe, amount)
            }
        }
    }
}

/// Shading inputs for the GPU surface pass. `aux` packs, in order:
/// - 0..10: five spine bands (center+width, tangent+extent)
/// - 10..30: four legs, five vec4 each (paw, shoulder, anchor, toe_dir, foot)
/// - 30..42: ear inverse frames (two mat3 columns)
/// - 42..81: tail frames (thirteen mat3 columns)
/// - 81..94: tail joints
pub(super) struct FurGpu {
    pub base: Vec3,
    pub rim: Vec3,
    pub head: Vec3,
    pub head_inverse: Mat3,
    pub pelvis: Vec3,
    pub back: Vec3,
    pub chest: Vec3,
    pub spinner_alpha: f32,
    pub aux: [[f32; 4]; 94],
}

pub(super) fn fur_gpu(b: &Skeleton, coat: CatCoat, p: &Pose) -> FurGpu {
    let fur = Fur::new(b, coat, p);
    let mut aux = [[0.; 4]; 94];
    for (i, band) in fur.bands.iter().enumerate() {
        aux[i * 2] = [band.center.x, band.center.y, band.center.z, band.width];
        aux[i * 2 + 1] = [band.tangent.x, band.tangent.y, band.tangent.z, band.extent];
    }
    for (i, limb) in b.legs.iter().enumerate() {
        let anchor = b.chest.lerp(b.pelvis, if i < 2 { 0. } else { 1. });
        let base = 10 + i * 5;
        aux[base] = [limb.paw.x, limb.paw.y, limb.paw.z, 0.];
        aux[base + 1] = [limb.shoulder.x, limb.shoulder.y, limb.shoulder.z, 0.];
        aux[base + 2] = [anchor.x, anchor.y, anchor.z, 0.];
        aux[base + 3] = [limb.toe_dir.x, limb.toe_dir.y, limb.toe_dir.z, 0.];
        aux[base + 4] = [limb.foot.x, limb.foot.y, limb.foot.z, 0.];
    }
    if let Some(frame) = &fur.longhair {
        for (e, mat) in frame.ear_inverse.iter().enumerate() {
            for (c, axis) in [mat.x_axis, mat.y_axis, mat.z_axis].into_iter().enumerate() {
                aux[30 + e * 3 + c] = [axis.x, axis.y, axis.z, 0.];
            }
        }
        for (i, mat) in frame.tail_frame.iter().enumerate() {
            for (c, axis) in [mat.x_axis, mat.y_axis, mat.z_axis].into_iter().enumerate() {
                aux[42 + i * 3 + c] = [axis.x, axis.y, axis.z, 0.];
            }
        }
        for (i, joint) in b.tail.iter().enumerate() {
            aux[81 + i] = [joint.x, joint.y, joint.z, 0.];
        }
    }
    FurGpu {
        base: fur.base,
        rim: fur.rim,
        head: b.head,
        head_inverse: fur.head_inverse,
        pelvis: b.pelvis,
        back: b.back,
        chest: b.chest,
        spinner_alpha: p.spinner.alpha,
        aux,
    }
}
