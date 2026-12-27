//! Facial marks use tangent coordinates on the skull and muzzle. Effects such as
//! sleeping letters and hearts stay upright in screen space.
use super::*;
use cat_core::CatCoat;
use cat_core::i18n::{Locale, current_locale};
use tiny_skia::{
    BlendMode, Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Stroke, Transform,
};

type Rgb = [u8; 3];
const AMBER: Rgb = [234, 183, 60];
const PAPER: Rgb = [246, 246, 243];
const INK: Rgb = [43, 43, 43];
const TABBY_INK: Rgb = [66, 44, 43];
const EYELINER: Rgb = [35, 26, 23];
const IRIS: Rgb = [214, 191, 131];
const PUPIL: Rgb = [20, 18, 18];
const CATCHLIGHT: Rgb = [255, 255, 249];
const NOSE: Rgb = [206, 137, 124];
const LIP: Rgb = [107, 81, 76];

struct Brush<'a> {
    pm: &'a mut Pixmap,
    /// Optional separate layer for `DestinationOver` strokes so the GPU path
    /// can composite them underneath the body instead of into the same pixmap.
    back: Option<&'a mut Pixmap>,
    alpha: f32,
    behind: bool,
}

impl Brush<'_> {
    fn path(&mut self, points: &[Vec2], color: Rgb, width: f32, closed: bool) {
        if points.len() < 2 || self.alpha < 0.01 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].x, points[0].y);
        for v in &points[1..] {
            pb.line_to(v.x, v.y);
        }
        if closed {
            pb.close();
        }
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(
            color[0],
            color[1],
            color[2],
            (255. * self.alpha) as u8,
        ));
        let dest_over = self.behind;
        if dest_over {
            paint.blend_mode = BlendMode::DestinationOver;
        }
        let pm: &mut Pixmap = match (dest_over, self.back.as_deref_mut()) {
            (true, Some(back)) => back,
            _ => self.pm,
        };
        if width == 0. {
            pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        } else {
            let stroke = Stroke {
                width: width * PIXELS,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    fn sticker(&mut self, points: &[Vec2], color: Rgb, width: f32) {
        if self.behind {
            self.path(points, color, width, width == 0.);
            self.path(points, PAPER, width + 2.5, width == 0.);
        } else {
            self.path(points, PAPER, width + 2.5, width == 0.);
            self.path(points, color, width, width == 0.);
        }
    }
}

fn circle(t: f32) -> Vec2 {
    Vec2::from_angle(t * TAU)
}

/// Re-project a line drawn in a tangent plane, omitting samples facing away
/// from the camera or hidden by a closer body part.
struct Decal<'a> {
    b: &'a Skeleton,
    layer: &'a Surface,
    origin: Vec3,
    radii: Vec3,
    center: Vec3,
    right: Vec3,
    up: Vec3,
    facing: f32,
}

impl<'a> Decal<'a> {
    fn new(b: &'a Skeleton, layer: &'a Surface, azimuth: f32, elevation: f32) -> Self {
        Self::on(b, layer, Vec3::ZERO, SKULL, azimuth, elevation)
    }

    fn on(
        b: &'a Skeleton,
        layer: &'a Surface,
        origin: Vec3,
        radii: Vec3,
        azimuth: f32,
        elevation: f32,
    ) -> Self {
        let (s, c) = elevation.sin_cos();
        let dir = vec3(azimuth.sin() * c, s, azimuth.cos() * c);
        let center = dir / (dir / radii).length();
        let normal = (center / (radii * radii)).normalize();
        let right = Vec3::Y.cross(normal).normalize();
        let up = normal.cross(right);
        let facing = project((b.head_axes * normal).normalize()).z;
        Self {
            b,
            layer,
            origin,
            radii,
            center,
            right,
            up,
            facing,
        }
    }

    fn local(&self, d: Vec2) -> Vec3 {
        let q = self.center + self.right * d.x + self.up * d.y;
        self.origin + q / (q / self.radii).length()
    }

    fn point(&self, d: Vec2) -> Option<Vec2> {
        let q = self.local(d);
        let at = self.b.head + self.b.head_axes * q;
        let normal =
            (self.b.head_axes * ((q - self.origin) / (self.radii * self.radii))).normalize();
        (project(normal).z > 0.04 && self.layer.visible(at, true)).then(|| screen(at))
    }

    fn trace<const N: usize>(
        &self,
        brush: &mut Brush,
        pts: [Vec2; N],
        color: Rgb,
        width: f32,
        closed: bool,
    ) {
        let mut buffer = [Vec2::ZERO; N];
        let mut count = 0;
        for p in pts {
            if let Some(v) = self.point(p) {
                buffer[count] = v;
                count += 1;
            } else if width > 0. && count > 0 {
                brush.path(&buffer[..count], color, width, false);
                count = 0;
            }
        }
        brush.path(
            &buffer[..count],
            color,
            width,
            closed && (width == 0. || count == N),
        );
    }
}

fn ring<const N: usize>(f: impl Fn(f32) -> Vec2) -> [Vec2; N] {
    std::array::from_fn(|i| f(i as f32 / N as f32))
}

/// Keep the lids centred on the eye sockets. Only the pupils track the pointer.
fn maine_eye(brush: &mut Brush, eye: &Decal, p: &Pose, sign: f32) {
    let e = p.eyes;
    let happy = e.happy.clamp(0., 1.);
    let open = e.open.clamp(0., 1.12) * (1. - happy);
    // The outer corner sits slightly higher. A flatter upper lid shades the
    // iris while the lower lid keeps its round arc.
    let lid = |v: Vec2| {
        let closed = (2. * happy - 0.85) * (1. - v.x * v.x);
        let y = if v.y >= 0. {
            3.25 * v.y * (1. - 0.34 * v.x * v.x)
        } else {
            3.8 * v.y
        };
        vec2(
            4.7 * v.x,
            0.22 * sign * v.x + closed * (1. - open) + y * open,
        )
    };
    let outline = ring::<36>(|t| lid(circle(t)));
    if open > 0.12 {
        // Shape the iris and glint with the blink, so no light leaks across a shut lid.
        let oval = |x, y, w, h| {
            ring::<28>(|t| {
                let v = circle(t);
                let dx = x + w * v.x;
                let mid = lid(vec2(dx / 4.7, 0.)).y;
                vec2(dx, mid + open * (y + h * v.y))
            })
        };
        eye.trace(brush, outline, [135, 92, 49], 0., true);
        eye.trace(brush, oval(0., -0.25, 4.05, 3.16), IRIS, 0., true);
        let x = e.look_x.clamp(-1., 1.) * 0.85;
        let y = e.look_y.clamp(-1., 1.) * 0.45 - 0.1;
        // Raise a paw to pounce, dilating the pupil beyond its resting size.
        // Normal walking stays below the threshold.
        let raised = smooth((p.legs[0].y.max(p.legs[1].y) - 18.) / 30.);
        let focus = x.hypot(y) + (e.open - 1.).max(0.) * 3. + 0.75 * raised;
        let radius = 2.14 + 0.47 * focus.min(1.);
        eye.trace(
            brush,
            oval(x, y, radius + 0.68, 2.78),
            [170, 174, 117],
            0.,
            true,
        );
        eye.trace(brush, oval(x, y, radius, 2.47), PUPIL, 0., true);
        eye.trace(
            brush,
            oval(x + 1., y - 0.91, 0.44, 0.37),
            [185, 181, 155],
            0.,
            true,
        );
        eye.trace(
            brush,
            oval(x - 0.92, y + 1.25, 0.84, 0.84),
            CATCHLIGHT,
            0.,
            true,
        );
    }
    let width = 0.53 + eye.facing * 0.22;
    if open > 0.12 {
        eye.trace(brush, outline, EYELINER, width * 0.82, true);
    }
    let upper = std::array::from_fn::<_, 19, _>(|i| lid(circle(i as f32 / 36.)));
    eye.trace(brush, upper, EYELINER, width * 1.23, false);
    let corner = [
        vec2(-5.28 * sign, -0.65),
        vec2(-4.68 * sign, -0.22),
        vec2(-4.1 * sign, -0.68 * open),
    ];
    eye.trace(brush, corner, EYELINER, width * 0.76, true);
}

/// Fan out in head space, then taper the projected strand to a hairline.
/// A far whisker can emerge from behind the cheek; a paw hides the whole root.
fn whisker(brush: &mut Brush, pad: &Decal, sign: f32, band: f32, length: f32) {
    let root = vec2(4.15 * sign, band * 1.15);
    let start = pad.b.head + pad.b.head_axes * pad.local(root);
    if !pad.layer.visible(start, true) {
        return;
    }
    const N: usize = 13;
    let mut points = [Vec2::ZERO; N];
    let mut count = 0;
    for i in 0..N {
        let t = i as f32 / (N - 1) as f32;
        let along = vec3(sign * length, 5.4 * band + 3. - t * 5., 4.8);
        let at = start + pad.b.head_axes * (along * t);
        if !pad.layer.visible(at, false) {
            if count == 0 {
                continue;
            }
            break;
        }
        points[count] = screen(at);
        count += 1;
    }
    if count < 2 {
        return;
    }
    for (color, radius) in [([116, 116, 124], 0.58), ([255; 3], 0.42)] {
        let mut edge = [Vec2::ZERO; 2 * N];
        for i in 0..count {
            let tangent = points[(i + 1).min(count - 1)] - points[i.saturating_sub(1)];
            let taper = 1. - 0.86 * i as f32 / (N - 1) as f32;
            let side = tangent.perp().normalize_or_zero() * (PIXELS * radius * taper);
            edge[i] = points[i] + side;
            edge[2 * count - 1 - i] = points[i] - side;
        }
        brush.path(&edge[..2 * count], color, 0., true);
    }
}

fn maine_muzzle<'a>(
    brush: &mut Brush,
    layer: &'a Surface,
    b: &'a Skeleton,
    mouth: f32,
) -> (Decal<'a>, f32) {
    let view = b.head_axes.transpose() * vec3(0., ELEV_SIN, ELEV_COS);
    let visibility = smooth((view.z + 0.47) / 0.35);
    for sign in [-1., 1.] {
        let pad = Decal::on(b, layer, whisker_pad(sign), PAD_RADII, sign * 0.88, 0.);
        brush.alpha = visibility * smooth((pad.facing + 0.18) / 0.42);
        if brush.alpha < 0.01 {
            continue;
        }
        for (x, y) in [(-1.2, 0.95), (0.1, -1.32), (1.18, 0.55)] {
            let spot = vec2(sign * x, y);
            pad.trace(
                brush,
                ring::<10>(|t| spot + circle(t) * 0.48),
                [51, 42, 40],
                0.,
                true,
            );
        }
        for (band, length) in [(-1., 26.), (0., 31.), (1., 28.5)] {
            whisker(brush, &pad, sign, band, length);
        }
    }
    // Wrap the marks partway around the near side of the snout. At a
    // tangent, the pink nose and one corner of the smile still read.
    let side = view.x.atan2(view.z.max(0.));
    let nose = Decal::on(
        b,
        layer,
        NOSE_TIP,
        NOSE_RADII + Vec3::splat(0.2),
        side * 0.94,
        0.,
    );
    let muzzle = Decal::on(
        b,
        layer,
        vec3(0., -11.45, 20.),
        vec3(10., 10., 7.5),
        side * 0.4,
        0.,
    );
    brush.alpha = visibility;
    if mouth < 0.08 {
        if let (Some(tip), Some(lip)) = (nose.point(vec2(0., -1.25)), muzzle.point(Vec2::ZERO)) {
            brush.path(&[tip, lip], TABBY_INK, 0.62, false);
        }
        for sign in [-1., 1.] {
            let lip = ring::<14>(|t| vec2(7.6 * sign * t, -(t * 3.7).sin() * 1.15));
            muzzle.trace(brush, lip, LIP, 0.68, false);
        }
    }
    let leather = [
        vec2(-2.75, 0.66),
        vec2(-2.17, 1.47),
        vec2(0., 1.57),
        vec2(2.17, 1.47),
        vec2(2.75, 0.66),
        vec2(2.25, -0.24),
        vec2(0.7, -1.6),
        vec2(0., -1.8),
        vec2(-0.7, -1.6),
        vec2(-2.25, -0.24),
    ];
    nose.trace(brush, leather, NOSE, 0., true);
    nose.trace(brush, leather, TABBY_INK, 0.66, true);
    for side in [-1., 1.] {
        let nostril = [
            vec2(side * 2.45, 0.51),
            vec2(side * 1.58, 0.18),
            vec2(side * 1.28, -0.32),
        ];
        nose.trace(brush, nostril, TABBY_INK, 0.56, false);
    }
    (muzzle, visibility)
}

fn face(brush: &mut Brush, layer: &Surface, b: &Skeleton, p: &Pose, coat: CatCoat) {
    let e = p.eyes;
    let maine = coat == CatCoat::MaineCoon;
    for sign in [-1., 1.] {
        let mark = if maine {
            Decal::new(b, layer, sign * 0.444, 0.045)
        } else {
            Decal::new(
                b,
                layer,
                sign * 0.485 + e.look_x * 0.09,
                0.12 + e.look_y * 0.09,
            )
        };
        if mark.facing < 0.07 {
            continue;
        }
        brush.alpha = smooth((mark.facing - 0.07) / 0.19);
        let eye = match coat {
            CatCoat::Black => AMBER,
            CatCoat::Orange => [255, 243, 214],
            CatCoat::Tuxedo => [154, 226, 98],
            CatCoat::Calico => [232, 168, 48],
            CatCoat::MaineCoon => IRIS,
            CatCoat::White if sign > 0. => AMBER,
            CatCoat::White | CatCoat::Siamese => [94, 184, 255],
        };
        let lid = match coat {
            CatCoat::Orange | CatCoat::White | CatCoat::Calico => [74, 31, 6],
            _ => eye,
        };
        let width = (0.68 + mark.facing).min(1.5);
        if e.dizzy > 0.5 {
            let spiral = ring::<38>(|t| {
                circle(t * 2.15 + sign * e.phase / TAU) * vec2(sign, 1.) * (0.4 + t * 6.)
            });
            mark.trace(brush, spiral, lid, width * 0.94, false);
            continue;
        }
        if maine {
            maine_eye(brush, &mark, p, sign);
            continue;
        }
        let happy = e.happy.clamp(0., 1.);
        let open = e.open.clamp(0., 1.2);
        let eye_ring = ring::<32>(|t| {
            let v = circle(t);
            let arch = v.y.abs() * 5.6;
            let closed = 1.3 - arch * 0.52;
            let y = closed * (1. - open.min(1.)) + 5.6 * v.y * open;
            vec2(v.x * 5.6, y * (1. - happy) + (arch * 0.64 - 2.) * happy)
        });
        let squinting = happy > 0.5 || open < 0.4;
        if coat != CatCoat::Black && !squinting {
            mark.trace(brush, eye_ring, [29, 13, 4], 0., true);
        }
        mark.trace(
            brush,
            eye_ring,
            if squinting { lid } else { eye },
            width,
            true,
        );
    }
    let muzzle = maine.then(|| maine_muzzle(brush, layer, b, p.mouth));
    if p.mouth > 0.03 {
        let (m, visibility) = muzzle.unwrap_or_else(|| (Decal::new(b, layer, 0., -0.3), 1.));
        brush.alpha = visibility * smooth((m.facing - 0.06) / 0.18);
        let w = (2.8 + 5.2 * p.mouth.sqrt()) * if maine { 0.78 } else { 1. };
        let h = if maine { 7.6 } else { 12.5 } * p.mouth;
        let lip = if maine { 0. } else { 1.8 };
        let opening = ring::<28>(|t| {
            let v = circle(t);
            vec2(w * v.x, lip + h * v.y * if v.y > 0. { 0.2 } else { 1. })
        });
        m.trace(
            brush,
            opening,
            if matches!(coat, CatCoat::Orange | CatCoat::MaineCoon) {
                [107, 20, 32]
            } else {
                [163, 42, 56]
            },
            0.,
            true,
        );
        m.trace(
            brush,
            ring::<20>(|t| circle(t) * vec2(w * 0.6, h * 0.22) + vec2(0., lip - h * 0.72)),
            [242, 135, 140],
            0.,
            true,
        );
        if p.mouth > 0.35 {
            for side in [-w, w] {
                m.trace(
                    brush,
                    [
                        vec2(side * 0.75, lip + 1.2),
                        vec2(side * 0.35, lip + 1.2),
                        vec2(side * 0.52, lip - 2.8),
                    ],
                    [255; 3],
                    0.,
                    true,
                );
            }
        }
    }
    if p.spinner.alpha > 0.01 {
        let dial = Decal::new(b, layer, 0., 0.99);
        for n in 0..8 {
            let t = n as f32 / 8.;
            let dir = circle(t + 0.25);
            brush.alpha = p.spinner.alpha * (1. - 0.81 * (p.spinner.phase - t).rem_euclid(1.));
            dial.trace(brush, [dir * 6.2, dir * 8.8], [255; 3], 2.1, false);
        }
    }
}

fn bubble(brush: &mut Brush, head: Vec2, p: &Pose, locale: Locale) {
    brush.alpha = p.fx.meow;
    let size = (0.65 + 0.35 * p.fx.loud) * PIXELS * p.fx.meow.sqrt();
    let center = head + vec2(-24., -55.) * PIXELS;
    for (at, r) in [
        (center, vec2(36., 13.) * size),
        (head + vec2(-9., -37.) * PIXELS, vec2(4., 3.) * size),
        (head + vec2(-4., -31.) * PIXELS, Vec2::splat(1.5 * size)),
    ] {
        let shape = ring::<40>(|t| at + circle(t) * r);
        brush.path(&shape, [255; 3], 0., true);
        brush.path(&shape, [10; 3], 1.6, true);
    }
    // Use the same hand-drawn lettering on systems without CJK fonts.
    // Keep the strokes of 喵 aligned as the lettering bobs.
    let paths: &[&[(f32, f32)]] = match locale {
        Locale::Zh => &[
            &[
                (-22., -3.5),
                (-17.5, -3.5),
                (-17.5, 4.),
                (-22., 4.),
                (-22., -3.5),
            ],
            &[(-14.8, -5.4), (-1.5, -5.4)],
            &[(-11.4, -7.5), (-11., -3.4)],
            &[(-5., -7.5), (-5.5, -3.4)],
            &[
                (-14., -1.2),
                (-2.5, -1.2),
                (-2.5, 7.),
                (-14., 7.),
                (-14., -1.2),
            ],
            &[(-8.2, -1.2), (-8.2, 7.)],
            &[(-14., 2.9), (-2.5, 2.9)],
            &[
                (1., 1.),
                (3., -0.8),
                (5., -1.2),
                (9., 1.2),
                (11., 0.9),
                (13., -1.),
            ],
            &[(20., -5.5), (19., 1.)],
            &[(19., 5.), (19., 5.4)],
        ],
        Locale::Ja => &[
            &[(-23., -3.8), (-15., -4.2)],
            &[(-25., 4.), (-13., 3.5)],
            &[(-9., 0.), (2., -2.), (-1., 2.)],
            &[(-6., -4.), (-3., 6.)],
            &[(7., 0.), (18., -0.5)],
            &[(25., -5.), (24., 1.)],
            &[(24., 4.), (24., 4.3)],
        ],
        Locale::En => &[
            &[(-26., 5.), (-26., -5.), (-22., 1.), (-18., -5.), (-18., 5.)],
            &[(-7., -5.), (-13., -5.), (-13., 5.), (-7., 5.)],
            &[(-13., 0.), (-8., 0.)],
            &[(9., -5.), (11., 5.), (14., -1.), (17., 5.), (20., -5.)],
            &[(25., -5.), (24., 1.)],
            &[(24., 4.), (24., 4.3)],
        ],
    };
    let point = |x: f32, y: f32| {
        let phase = if locale == Locale::Zh {
            x.max(0.) * 0.3
        } else {
            x
        };
        center + vec2(x, y + 0.6 * (p.fx.boil + phase).sin()) * size
    };
    let width = if locale == Locale::Zh {
        1.55 * size / PIXELS
    } else {
        2.
    };
    for path in paths {
        let pts: Vec<_> = path.iter().map(|&(x, y)| point(x, y)).collect();
        brush.path(&pts, [8; 3], width, false);
    }
    if locale == Locale::En {
        brush.path(
            &ring::<20>(|t| point(1., 0.) + circle(t) * vec2(4.5, 5.) * size),
            [8; 3],
            2.,
            true,
        );
    }
}

pub(super) fn draw(pm: &mut Pixmap, layer: &Surface, b: &Skeleton, p: &Pose, coat: CatCoat) {
    draw_with(pm, None, layer, b, p, coat);
}

/// Draw facial marks and effects into two transparent layers: `front` is
/// composited over the body, `back` (DestinationOver strokes) underneath it.
pub(super) fn draw_layers(
    front: &mut Pixmap,
    back: &mut Pixmap,
    layer: &Surface,
    b: &Skeleton,
    p: &Pose,
    coat: CatCoat,
) {
    draw_with(front, Some(back), layer, b, p, coat);
}

fn draw_with(
    pm: &mut Pixmap,
    back: Option<&mut Pixmap>,
    layer: &Surface,
    b: &Skeleton,
    p: &Pose,
    coat: CatCoat,
) {
    let mut brush = Brush {
        pm,
        back,
        alpha: 1.,
        behind: false,
    };
    face(&mut brush, layer, b, p, coat);
    let fx = p.fx;
    let head = screen(b.head);
    if fx.stars > 0.01 {
        for i in 0..5 {
            let dir = circle(i as f32 / 5. + fx.phase);
            let at = screen(b.head + vec3(dir.x * 24., 40. + 3. * dir.x * dir.y, dir.y * 24.));
            let r = (3.5 + 0.6 * dir.y) * PIXELS * (0.4 + 0.6 * fx.stars);
            let star = std::array::from_fn::<_, 10, _>(|k| {
                at + circle(k as f32 / 10. - 0.25) * r * if k % 2 == 0 { 1. } else { 0.52 }
            });
            brush.alpha = fx.stars;
            brush.behind = dir.y < 0.;
            brush.sticker(&star, AMBER, 0.);
        }
    }
    brush.behind = false;
    for i in 0..3 {
        let t = (fx.phase + i as f32 / 3.).rem_euclid(1.);
        let fade = smooth(t / 0.16) * smooth((1. - t) / 0.28);
        if fx.zzz > 0.01 {
            let at = head + vec2(17. + 17. * t + 2. * (t * 7.).sin(), -20. - 30. * t) * PIXELS;
            let s = PIXELS * (2.4 + 3. * t);
            brush.alpha = fade * fx.zzz;
            brush.sticker(
                &[
                    at + vec2(-1., -0.8) * s,
                    at + vec2(0.6, -1.1) * s,
                    at + vec2(-0.6, 1.1) * s,
                    at + vec2(1., 0.8) * s,
                ],
                [58; 3],
                1.5 + 0.7 * t,
            );
        }
        if fx.hearts > 0.01 {
            let side = if i == 1 { -1. } else { 1. };
            let at = head
                + vec2(
                    side * (22. + 9. * t + 2.5 * (9. * t + i as f32).sin()),
                    -14. - 32. * t,
                ) * PIXELS;
            let s = (2.6 + 2.2 * smooth(t * 2.)) * PIXELS;
            let heart = ring::<32>(|t| {
                let a = t * TAU;
                at + vec2(
                    a.sin().powi(3),
                    -0.81 * a.cos()
                        + 0.31 * (2. * a).cos()
                        + 0.13 * (3. * a).cos()
                        + 0.06 * (4. * a).cos(),
                ) * s
            });
            brush.alpha = fade * fx.hearts;
            brush.sticker(&heart, AMBER, 0.);
        }
        if fx.purr > 0.01 {
            let m = (t + fx.phase).fract();
            let c = screen(b.chest.lerp(b.head, 0.15));
            brush.alpha = smooth(m * 4.) * smooth((1. - m) / 0.45) * fx.purr;
            for side in [-1., 1.] {
                let x = (b.head.x * side)
                    .max(b.chest.x * side - 6.)
                    .max(b.pelvis.x * side - 7.);
                let arc = ring::<14>(|t| {
                    let angle = 0.6 * t - 0.3;
                    vec2(CENTER.x + side * x * PIXELS, c.y)
                        + vec2(side * angle.cos(), angle.sin()) * (29. + m * 11.) * PIXELS
                });
                brush.path(&arc, [141; 3], 1.5, false);
            }
        }
    }
    if fx.meow > 0.01 {
        bubble(&mut brush, head, p, current_locale());
    }
    let flash = fx.impact_l.max(fx.impact_r);
    if flash > 0.01 {
        let both = fx.impact_l.min(fx.impact_r) > 0.01;
        let foot = if both {
            b.legs[0].foot.lerp(b.legs[1].foot, 0.5)
        } else {
            b.legs[usize::from(fx.impact_r > 0.)].foot
        };
        let ground = vec3(foot.x, p.root.y, foot.z);
        brush.alpha = flash * 1.8;
        brush.behind = p.root.yaw.cos() < 0.1;
        for n in -2_i32..=2 {
            let a = p.root.yaw + n as f32 * 0.62;
            let dir = vec3(a.sin(), 0., a.cos());
            let radius = (if both { 17. } else { 11. }) + (1. - flash) * 7.;
            let from = ground + dir * radius;
            let to = from + dir * (3. + 5. * flash) * if n % 2 == 0 { 1. } else { 0.6 };
            brush.sticker(&[screen(from), screen(to)], INK, 2.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{CatWorld, PhysicsParams};

    #[test]
    fn translated_meows_fit_inside_the_same_bubble() {
        let mut state = CatWorld::new(PhysicsParams::default()).snapshot();
        state.action = CatAction::Meow;
        state.action_progress = 0.45;
        let pose = sample(&state);
        let frames = [Locale::Zh, Locale::Ja, Locale::En].map(|locale| {
            let mut pm = Pixmap::new(264, 208).unwrap();
            let mut brush = Brush {
                pm: &mut pm,
                back: None,
                alpha: 1.,
                behind: false,
            };
            bubble(&mut brush, vec2(182., 180.), &pose, locale);
            pm
        });
        for i in 0..3 {
            let a = frames[i].pixels();
            let b = frames[(i + 1) % 3].pixels();
            assert!(a.iter().zip(b).all(|(a, b)| a.alpha() == b.alpha()));
            assert!(a.iter().zip(b).filter(|(a, b)| a != b).count() > 500);
        }
    }

    #[test]
    fn maine_pupils_follow_and_dilate_without_moving_the_lids() {
        let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
        s.coat = CatCoat::MaineCoon;
        s.action = CatAction::Idle;
        s.yaw = FRAC_PI_2;
        let mut marks = |look_x| {
            s.eye_look = (look_x, 0.);
            let mut rig = ProceduralCatRig::new();
            let pixels = rig.render_frame(&s).as_chunks::<4>().0;
            [PUPIL, EYELINER].map(|ink| {
                let mut count = 0;
                let mut sum = 0;
                for (i, p) in pixels.iter().enumerate() {
                    if p[..3] == ink && p[3] == 255 {
                        count += 1;
                        sum += i % RIG_TEX_SIZE as usize;
                    }
                }
                assert!(count > 0);
                (count, sum as f32 / count as f32)
            })
        };
        let [(rest, x), lids] = marks(0.);
        let [(focus, gaze), turned] = marks(1.);
        assert!(focus > rest && gaze > x + 0.5);
        assert_eq!(lids, turned);
    }

    #[test]
    fn maine_profiles_keep_a_pink_nose_and_a_mouth_line() {
        for yaw in [0., std::f32::consts::PI] {
            let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
            s.coat = CatCoat::MaineCoon;
            s.yaw = yaw;
            s.action_progress = 0.1;
            let mut rig = ProceduralCatRig::new();
            let pixels = rig.render_frame(&s).as_chunks::<4>().0;
            let count = |color: Rgb| pixels.iter().filter(|p| p[..3] == color).count();
            assert!(count(NOSE) >= 3, "nose lost in profile at {yaw}");
            assert!(count(LIP) >= 2, "lip lost in profile at {yaw}");
        }
    }

    #[test]
    fn maine_face_marks_follow_the_head_and_closed_lids() {
        let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
        s.coat = CatCoat::MaineCoon;
        let mut marks = |action, yaw| {
            s.action = action;
            s.yaw = yaw;
            s.action_progress = 0.42;
            let mut rig = ProceduralCatRig::new();
            // Pale guard hairs can match a catchlight exactly. Keep the
            // real depth buffer but inspect the face paint on its own.
            let pose = rig.animator.update(&s, 1.);
            let bones = Skeleton::solve(&pose, s.coat);
            rig.surface.draw(&mut rig.output, &bones, &pose, s.coat);
            rig.output.fill(Color::TRANSPARENT);
            let mut brush = Brush {
                pm: &mut rig.output,
                back: None,
                alpha: 1.,
                behind: false,
            };
            face(&mut brush, &rig.surface, &bones, &pose, s.coat);
            let pixels = rig.output.data().as_chunks::<4>().0;
            [IRIS, CATCHLIGHT, NOSE].map(|ink| {
                pixels
                    .iter()
                    .filter(|p| p[..3] == ink && p[3] == 255)
                    .count()
            })
        };
        let [iris, shine, nose] = marks(CatAction::Idle, FRAC_PI_2);
        assert!(iris > 0 && shine > 0 && nose > 0);
        assert_eq!(marks(CatAction::Idle, -FRAC_PI_2), [0; 3]);
        let [iris, shine, nose] = marks(CatAction::Meow, FRAC_PI_2);
        assert!(
            iris == 0 && shine == 0 && nose > 0,
            "iris {iris} shine {shine} nose {nose}"
        );
        let [iris, shine, _] = marks(CatAction::Sleep, 1.5 * FRAC_PI_2);
        assert_eq!((iris, shine), (0, 0));
    }
}
