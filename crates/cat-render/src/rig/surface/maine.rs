//! Long-haired silver tabby. All markings and locks follow the pose, including
//! the ear flicks, the ruff under the jaw and the tail curling across the paws.
use super::*;

const PEARL: Vec3 = vec3(248., 244., 235.);
const MIST: Vec3 = vec3(218., 215., 210.);
const SMOKE: Vec3 = vec3(106., 102., 105.);
const CHARCOAL: Vec3 = vec3(55., 49., 50.);
const EAR_BASE: Vec3 = vec3(15., 10., -2.);

fn ear_axes(p: &Pose) -> [Mat3; 2] {
    std::array::from_fn(|i| {
        let side = if i == 0 { 1. } else { -1. };
        let ear = p.ears[i];
        rotation(0., -ear.pitch, -side * ear.splay) * Mat3::from_diagonal(vec3(side, 1., 1.))
    })
}

fn ear_center(t: f32) -> Vec3 {
    vec3(6.8 * t, 23. * t, 1.2 - 2. * t)
}

impl Surface {
    /// Taper from a round root into a narrow point along a lock of fur.
    fn lock(&mut self, root: Vec3, end: Vec3, radius: f32, part: Part, along: f32) {
        let axis = end - root;
        let z = axis.normalize_or(Vec3::Y);
        let x = z.any_orthonormal_vector();
        let y = z.cross(x);
        for j in 0..=4 {
            let t = j as f32 / 4.;
            let width = radius * (1. - t) + 0.48;
            let length = width.max(axis.length() * 0.18);
            self.ellipsoid(
                root + axis * t,
                Mat3::from_cols(x * width, y * width, z * length),
                part,
                along,
            );
        }
    }

    fn tufted_ears(&mut self, b: &Skeleton, p: &Pose) {
        for (i, rot) in ear_axes(p).into_iter().enumerate() {
            let base = if i == 0 {
                EAR_BASE
            } else {
                EAR_BASE.with_x(-EAR_BASE.x)
            };
            let frame = b.head_axes * rot;
            let at = |offset| b.head + b.head_axes * base + frame * offset;
            for j in 0..=12 {
                let t = j as f32 / 12.;
                let w = 1.65 + 10. * (1. - t.powf(1.55));
                let radii = vec3(w, 1.9 + w * 0.44, 1. + 0.51 * w);
                self.ellipsoid(
                    at(ear_center(t)),
                    frame * Mat3::from_diagonal(radii),
                    Part::Ear,
                    t,
                );
            }
            // Short pale tips, with longer furnishings sweeping out of the shell.
            self.lock(
                at(ear_center(0.88)),
                at(vec3(8.2, 26.5, -1.1)),
                1.35,
                Part::Ear,
                1.,
            );
            for (j, h) in [7., 10.].into_iter().enumerate() {
                self.lock(
                    at(vec3(2., h, 5.)),
                    at(vec3(14. - j as f32, h - 3.6, 5.2)),
                    0.68,
                    Part::Ear,
                    -1.,
                );
            }
        }
    }

    pub(super) fn long_coat(&mut self, b: &Skeleton, p: &Pose) {
        self.tufted_ears(b, p);
        // Tufts overlap the next tail segment and taper with the plume.
        for i in [2, 4, 6, 8, 10] {
            let start = b.tail[i];
            let axis = (b.tail[i + 2] - b.tail[i - 1]).normalize_or_zero();
            let sideways = vec3(0., ELEV_SIN, ELEV_COS).cross(axis);
            let radius = tail_radius(i + 1, CatCoat::MaineCoon);
            for sign in [-1., 1.] {
                let fringe = sideways * sign;
                self.lock(
                    start + fringe * (0.55 * radius),
                    b.tail[i + 1] + axis * (2. + sign * 1.1) + fringe * (radius + 0.42),
                    0.42 * radius,
                    Part::Tail,
                    (i as f32 + 1.) / 12.,
                );
            }
        }
        let on_head = |v| b.head + b.head_axes * v;
        for side in [-1., 1.] {
            let mirror = vec3(side, 1., 1.);
            for (root, end, radius) in [
                (vec3(19., 1., 5.), vec3(28., -3., 3.), 6.3),
                (vec3(18., -3., 7.), vec3(30., -9., 6.), 7.7),
                (vec3(16., -7., 8.), vec3(28., -15., 7.), 7.4),
                (vec3(13., -10., 8.), vec3(24., -19., 8.), 6.9),
                (vec3(9., -13., 9.), vec3(17., -22., 8.), 5.9),
            ] {
                self.lock(
                    on_head(mirror * root),
                    on_head(mirror * end),
                    radius,
                    Part::Ruff,
                    0.,
                );
            }
        }
        // Blend the collar into the chest. Keeping the front of the mane
        // separate leaves the paws free to pass in front of it.
        let neck = b.head.lerp(b.chest, 0.62);
        let front = on_head(vec3(0., -14., 11.)).lerp(b.chest, 0.36);
        let down = (b.chest - b.head).normalize_or(-b.head_axes.y_axis);
        let across = b.head_axes.x_axis.normalize_or(Vec3::X);
        self.ellipsoid(neck, Mat3::from_diagonal(Vec3::splat(19.2)), Part::Ruff, 1.);
        for i in -3..=3 {
            let u = i as f32 / 3.;
            let tip = front + down * (18. - 7. * u.abs()) + across * (18. * u + 0.9);
            self.lock(front + across * 12. * u, tip, 6.4, Part::Ruff, 1.);
        }
    }
}

// Smooth value noise in coat coordinates. The second axis stretches each
// strand along its lock. No screen coordinates or frame seeds enter the dye.
fn strand(across: f32, along: f32) -> f32 {
    let a = across.floor();
    let b = along.floor();
    let ix = (a as i32) as u32;
    let iy = (b as i32) as u32;
    let seed = ix
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add(iy.wrapping_mul(0x85eb_ca6b));
    let sample = |k: u32| {
        let v = (k ^ (k >> 16)).wrapping_mul(0x7feb_352d);
        (v as i32) as f32 * (1. / 2147483648.)
    };
    let u = smooth(across - a);
    let row = |k: u32| sample(k) * (1. - u) + sample(k.wrapping_add(0x9e37_79b9)) * u;
    let v = smooth(along - b);
    row(seed) * (1. - v) + row(seed.wrapping_add(0x85eb_ca6b)) * v
}

fn fibres(across: f32, along: f32) -> f32 {
    let wave = strand(across * 0.35, along * 0.13);
    let fine = strand(1.25 * across + wave * 0.85, along * 0.26);
    fine + wave * 0.68
}

fn band(d: f32, radius: f32, feather: f32) -> f32 {
    smooth(0.5 + (radius - d.abs()) / feather)
}

// Parallel-transport a transverse axis from the tail base to its tip.
// Projecting onto the head or camera axes would move the fur as the cat turns.
pub(super) struct CoatSpace {
    ear_inverse: [Mat3; 2],
    tail_frame: [Mat3; 13],
}

impl CoatSpace {
    pub(super) fn new(b: &Skeleton, p: &Pose) -> Self {
        let mut x = rotation(p.root.yaw, p.root.pitch, p.root.roll)
            * Mat3::from_rotation_y(-p.tail.side)
            * Vec3::X;
        let tail_frame = std::array::from_fn(|i| {
            let z = (b.tail[(i + 1).min(12)] - b.tail[i.saturating_sub(1)]).normalize_or(Vec3::Z);
            let y = z.cross(x).normalize_or(z.any_orthonormal_vector());
            x = y.cross(z);
            Mat3::from_cols(x, y, z).transpose()
        });
        Self {
            ear_inverse: ear_axes(p).map(|v| v.transpose()),
            tail_frame,
        }
    }
}

impl Fur<'_> {
    fn ear_fur(&self, frame: &CoatSpace, local: Vec3, along: f32) -> Vec3 {
        let base = EAR_BASE.with_x(EAR_BASE.x.copysign(local.x));
        let v = frame.ear_inverse[usize::from(local.x < 0.)] * (local - base);
        let t = (v.y / 23.).clamp(0., 1.);
        let x = v.x - ear_center(t).x;
        let shell = smooth((v.z + 0.45) * 0.45);
        let mut fur = SMOKE.lerp(MIST, 0.65 * shell + 0.17 * t);
        let flow = v.y + 0.023 * (x + 1.5).powi(2) - x * (v.y - 11.) * 0.036;
        let hair = fibres(flow, x);
        let lining = smooth((8.5 - 6.8 * t * t - x.abs()) * 0.5)
            * smooth((v.y - 2.) * 0.29)
            * smooth((23. - v.y) * 0.42)
            * shell;
        let pink = vec3(180., 142., 137.).lerp(vec3(239., 207., 202.), smooth((v.y - 4.) / 12.));
        fur = fur.lerp(pink, lining);
        let fan = smooth((13. - v.y) / 14. + 0.37 - 0.036 * x + 0.96 * hair);
        let white = if along < 0. { 0.88 } else { shell * fan * 0.86 };
        let inner = fur.lerp(PEARL, white) + hair * 19.;
        self.base.lerp(inner, smooth((v.y + 1.7) / 8.))
    }

    fn silver_face(&self, local: Vec3) -> Vec3 {
        let x = local.x.abs();
        let y = local.y;
        let z = local.z;
        let front = smooth((z - 1.) * 0.12);
        let turn = smooth((x - 9. - 0.61 * y) / 11.);
        let hair = fibres(
            local.x / (1. + 0.017 * y) + 0.22 * (y * 0.75).sin(),
            y - z * 0.48,
        );
        let cheek_hair = fibres(y + 0.27 * x + 0.18 * z, local.x);
        let grain = hair * (1. - turn) + cheek_hair * turn;
        let mut fur = MIST.lerp(self.base, 0.23 + 0.6 * smooth((y - 1.) / 17.));

        // A narrow centre stripe with two broken tapered pairs on either side.
        let u = x + grain * 1.04;
        let rise = y - 5.;
        let brow = band(u - 9.7 - rise * 0.21, 1.04, 2.8) * smooth((y - 4.) / 4.);
        let inner = band(u - 3.1 - rise * 0.24, 1.15, 2.65);
        let split = smooth((y - 8.) / 4.);
        let crown = band(u, 1.35 - 0.62 * split, 2.2).max(inner);
        let taper = smooth((y - 3. - 0.35 * x) / 5.);
        let mark = (crown * taper).max(brow) * (0.74 + grain * 0.18);
        fur = fur.lerp(CHARCOAL, mark);

        // Narrow cream rims follow the eyes. The dark tear lines and
        // temples join the corners without crossing the light cheek fur.
        let eye = vec2((x - 9.5) / 6.4, (y - 1. - 0.2 * (x - 9.5)) / 5.15);
        let rim = smooth((1.28 - eye.length() + grain * 0.08) * 2.9) * front;
        let cheek = y - 0.22 * (x - 14.) + 0.14 * (z - 18.) + 0.61 * cheek_hair;
        let line = band(cheek - 2.2, 1.1, 2.5).max(0.57 * band(cheek + 3.8, 1.5, 3.3));
        fur = fur.lerp(
            SMOKE,
            0.51 * band(cheek + 4., 3.8, 5.) * smooth((x - 4.) / 10.) * front,
        );
        fur = fur.lerp(PEARL, rim);
        fur = fur.lerp(
            CHARCOAL,
            line * smooth((x - 13.) / 3.) * smooth((z + 3.) / 11.) * 0.67,
        );

        // Long shaded bridge, pale whisker pads and an ivory chin.
        let bridge = x - 4.4 - y * 0.17 + 0.23 * grain;
        let side = band(bridge, 0.72, 2.1) * smooth((2. - y) / 3.);
        let shaft = smooth((5. - x) / 3.5) * smooth((5. - y) / 10.);
        let lower = front * smooth((y + 10.5) / 3.);
        fur = fur.lerp(vec3(137., 125., 116.), shaft * lower);
        fur = fur.lerp(CHARCOAL, side * lower * 0.82);
        let muzzle = vec2((x - 7.) / 8.1, (y + 10.9) / 6.7);
        let pad = smooth((1.16 - muzzle.length() + grain * 0.12) * 1.65);
        let bib = smooth((-y - 6. + 0.8 * grain) / 8.);
        let white = pad.max(bib) * smooth((bridge + 1.8) / 3. + bib) * front;
        let jaw = smooth((-y - 11.) / 8.) * front;
        let chin = band(y + 13.7, 0.6, 2.7) * band(x, 6., 6.) * front;
        fur.lerp(PEARL, white) + grain * (19. - 9. * white) - 24. * jaw - 25. * chin
    }

    fn ruff(&self, v: Vec3) -> Vec3 {
        let x = v.x.abs();
        let y = v.y;
        let flow =
            (v.x + 0.61 * v.z + 0.9 * (0.58 * y + 0.14 * x).sin()) / (1. - y * 0.014).max(0.8);
        let wave = strand(flow * 0.29, y * 0.18);
        let hair = fibres(flow + 0.95 * wave, y);
        let shade = smooth((y + 21. + 1.8 * hair) / 17.) * smooth((22. - v.z) / 11.);
        let collar = smooth((-y - 14. + x * 0.28) / 12.);
        let curl = strand(flow * 0.5 + 0.68 * wave, 0.14 * y);
        let silver = MIST.lerp(self.base, smooth((y + 10.) * 0.1));
        let fur = PEARL.lerp(silver, shade).lerp(MIST, 0.53 * collar) + 12. * hair + 16. * curl
            - 14. * band(y + 19., 1.8, 6.);
        let join = smooth((1.14 - (v / SKULL).length()) * 7.) * smooth((y + 15.) * 0.16);
        if join > 0. {
            fur.lerp(self.silver_face(v), join)
        } else {
            fur
        }
    }

    fn mantle(&self, pos: Vec3, height: f32) -> Vec3 {
        let b = self.b;
        let axis = (b.chest - b.pelvis).normalize_or(Vec3::Z);
        let v = pos - b.pelvis;
        let length = v.dot(axis);
        let x = v.dot(b.back.cross(axis)).abs();
        let hair = fibres(x - height * 0.64 + 0.13 * length, length);
        let swell = strand(length * 0.13, x * 0.17);
        // The dark saddle runs lengthwise. It breaks into broad marbling
        // at the shoulders and fades into soft silver along the flanks.
        let u = x + hair + 1.4 * swell;
        let dorsal = band(u, 2.5, 4.2).max(band(u - 9.4 + 0.08 * length, 2., 3.5));
        let back = dorsal * smooth((height - 6.) / 8.);
        let curve = height - 0.023 * (length - 11.).powi(2) + 2.2 * swell + hair;
        let marble = band(curve - 1., 2.8, 6.) * smooth((x - 8.) / 6.);
        let coat = self.base.lerp(SMOKE, 0.1 + 0.22 * swell);
        let shoulder = smooth((length - 14.) / 10.);
        let stripe = back.max(marble * (0.47 + 0.33 * shoulder));
        let belly = smooth((3. - height + hair) / 14.);
        coat.lerp(CHARCOAL, 0.76 * stripe).lerp(PEARL, belly) + hair * 21.
    }

    fn stockings(&self, i: usize, pos: Vec3) -> Vec3 {
        let leg = &self.b.legs[i];
        let axis = (leg.shoulder - leg.paw).normalize_or_zero();
        let offset = pos - leg.paw;
        let u = offset.dot(axis);
        let cross = offset.dot(leg.toe_dir.cross(axis));
        let hair = fibres(cross + offset.dot(leg.toe_dir) * 0.63, u);
        // Keep the white sock on the paw when the knee folds up beside it.
        let h = u.max(offset.length() - 5.) + 0.33 * cross + 0.063 * cross * cross + hair * 0.79;
        let stripe = band(h - 7., 1.6, 2.8)
            .max(band(h - 13.8, 2.2, 3.))
            .max(band(h - 20.5, 2.1, 2.7));
        let fur = MIST
            .lerp(self.base, smooth(u / 17.))
            .lerp(CHARCOAL, 0.73 * stripe);
        let sock = smooth(((if i < 2 { 5. } else { 9. }) - h) / 5.);
        let toe = (pos - leg.foot).dot(leg.toe_dir);
        let seam = band(cross.abs() - 1.5, 0.24, 0.8) * smooth((toe - 3.6) / 3.) * sock;
        let fur = fur.lerp(PEARL, sock) + hair * (17. - 10. * sock) - 46. * seam;
        let join = smooth((u - leg.paw.distance(leg.shoulder) + 3.5 + hair) / 6.);
        fur.lerp(MIST, 0.49 * join)
    }

    fn plume(&self, frame: &CoatSpace, pos: Vec3, along: f32) -> Vec3 {
        // Interpolate between adjacent joint planes, including in a tight
        // curl where a tuft can overlap the neighbouring segment.
        let at = |i: usize| frame.tail_frame[i] * (pos - self.b.tail[i]);
        let node = (along * 12.).round() as usize;
        let i = if at(node).z < 0. {
            node.saturating_sub(1)
        } else {
            node.min(11)
        };
        let (a, b) = (at(i), at(i + 1));
        let t = a.z / (a.z - b.z).max(0.5);
        let v = a.lerp(b, t.clamp(0., 1.));
        let length = (i as f32 + t) * (PLUME_LENGTH / 12.);
        let hair = fibres(v.x + 0.42 * v.y, length) + 0.58 * fibres(v.y - 0.42 * v.x, length);
        let u = (length - 0.35 * v.x + 2.4 * hair) / PLUME_LENGTH;
        let dark = band(u - 0.37, 0.11, 0.31).max(smooth((u - 0.58) / 0.51));
        self.base.lerp(CHARCOAL, 0.12 + 0.68 * dark) + 18. * hair + 1.68 * v.y
    }

    pub(super) fn silver_tabby(
        &self,
        frame: &CoatSpace,
        pixel: Pixel,
        pos: Vec3,
        local: Vec3,
        height: f32,
    ) -> Vec3 {
        let color = match pixel.part {
            Part::Ear => self.ear_fur(frame, local, pixel.along),
            Part::Head => self.silver_face(local),
            Part::Ruff => self.ruff(local),
            Part::Body => self.mantle(pos, height),
            Part::Leg(i) => self.stockings(i, pos),
            Part::Tail => self.plume(frame, pos, pixel.along),
        };
        color.lerp(SMOKE, (1. - smooth(pixel.edge / 2.2)) * 0.49)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silver_face_keeps_light_eye_rims_and_a_shaded_bridge() {
        let pose = Pose::default();
        let bones = Skeleton::solve(&pose, CatCoat::MaineCoon);
        let coat = Fur::new(&bones, CatCoat::MaineCoon, &pose);
        for side in [-1., 1.] {
            let tone = |x: f32, y: f32| {
                let z = SKULL.z * (1. - (x / SKULL.x).powi(2) - (y / SKULL.y).powi(2)).sqrt();
                coat.silver_face(vec3(side * x, y, z)).y
            };
            assert!(tone(9.5, 5.2) > tone(10.5, 10.) + 32.);
            assert!(tone(7., -10.) > tone(3.5, -5.) + 48.);
        }
    }

    #[test]
    fn turning_the_head_does_not_move_the_fur_on_the_tail() {
        let sample_tail = |yaw| {
            let mut pose = Pose::default();
            pose.head.yaw = yaw;
            let bones = Skeleton::solve(&pose, CatCoat::MaineCoon);
            let coat = Fur::new(&bones, CatCoat::MaineCoon, &pose);
            let frame = coat.longhair.as_ref().unwrap();
            std::array::from_fn::<_, 13, _>(|i| {
                let at = bones.tail[i] + Vec3::X * tail_radius(i, CatCoat::MaineCoon);
                coat.plume(frame, at, i as f32 / 12.)
            })
        };
        assert_eq!(sample_tail(-0.6), sample_tail(0.6));
    }
}
