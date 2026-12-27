//! Long-haired silver tabby. All markings and locks follow the pose, including
//! the ear flicks, the ruff under the jaw and the tail curling across the paws.
use super::*;

const PEARL: Vec3 = vec3(254., 249., 239.);
const MIST: Vec3 = vec3(224., 221., 219.);
const SMOKE: Vec3 = vec3(117., 111., 119.);
const CHARCOAL: Vec3 = vec3(67., 60., 71.);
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
    // Broad light from above the left ear. Only take the slope of the
    // visible lock. A nearer paw casts shade instead of changing its normal.
    pub(super) fn coat_light(&self, i: usize, px: Pixel, color: Vec3) -> Vec3 {
        let inside = (6..SIDE - 6).contains(&(i % SIDE)) && (6..SIDE - 6).contains(&(i / SIDE));
        if !inside {
            return color;
        }
        let sample = |j: usize| {
            let other = self.field[j];
            let step = other.depth - px.depth;
            let slope = if px.part == other.part {
                smooth(other.edge) * smooth((9. - step.abs()) * 0.25)
            } else {
                0.
            };
            (step * slope, (1. - slope) * smooth((step - 0.8) * 0.15))
        };
        let (l, left) = sample(i - 6);
        let (r, right) = sample(i + 6);
        let (t, top) = sample(i - 6 * SIDE);
        let (b, _) = sample(i + 6 * SIDE);
        let light = (r - l) * 1.65 + (b - t) * 2.9;
        color * (1. - 0.076 * top - 0.039 * left - 0.027 * right) + 0.63 * light.clamp(-15., 14.)
    }

    /// Taper from a round root into a narrow point along a lock of fur.
    fn lock(&mut self, root: Vec3, end: Vec3, radius: f32, part: Part, along: f32) {
        let axis = end - root;
        let z = axis.normalize_or(Vec3::Y);
        let x = z.any_orthonormal_vector();
        let y = z.cross(x);
        for j in 0..=4 {
            let t = j as f32 / 5.;
            let width = radius * (1. - t * (t + 0.14)) + 0.35;
            let length = width.max(axis.length() * (0.36 - 0.2 * t));
            self.ellipsoid(
                root + axis * t,
                Mat3::from_cols(x * width, y * width, z * length),
                part,
                along,
            );
        }
    }

    fn tufted_ears(&mut self, b: &Skeleton, coat: &CoatSpace) {
        for (i, inverse) in coat.ear_inverse.iter().enumerate() {
            let base = if i == 0 {
                EAR_BASE
            } else {
                EAR_BASE.with_x(-EAR_BASE.x)
            };
            let frame = b.head_axes * inverse.transpose();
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
                at(vec3(9.1, 28.6, -1.1)),
                1.52,
                Part::Ear,
                1.,
            );
            self.lock(
                at(vec3(5., 8., 3.7)),
                at(vec3(15., 6., 4.4)),
                2.1,
                Part::Ear,
                -1.,
            );
        }
    }

    // Project each volume separately so the nearer cheek can hide the far
    // one. The sloping bridge and chin give the profile a short, square snout.
    fn muzzle(&mut self, b: &Skeleton, mouth: f32) {
        let mut volume = |offset: Vec3, radii: Vec3, pitch: f32| {
            self.ellipsoid(
                b.head + b.head_axes * offset,
                b.head_axes * Mat3::from_rotation_x(pitch) * Mat3::from_diagonal(radii),
                Part::Head,
                0.,
            );
        };
        volume(vec3(0., -3.8, 21.2), vec3(4.4, 3.75, 8.15), 0.53);
        for sign in [-1., 1.] {
            volume(whisker_pad(sign), PAD_RADII, 0.);
        }
        volume(
            vec3(0., -13.7 - 4. * mouth, 20.2 - 1.6 * mouth),
            vec3(7., 3.9, 6.5),
            0.,
        );
        volume(NOSE_TIP, NOSE_RADII, 0.);
    }

    pub(super) fn long_coat(&mut self, b: &Skeleton, coat: &CoatSpace, mouth: f32) {
        self.muzzle(b, mouth);
        self.tufted_ears(b, coat);
        // Tufts overlap the next tail segment and taper with the plume.
        for i in [2, 4, 6, 8, 10] {
            let start = b.tail[i];
            let axes = coat.tail_frame[i + 1].transpose();
            let (s, c) = (i as f32 * 1.24).sin_cos();
            let sideways = axes.x_axis * c + axes.y_axis * s;
            let radius = tail_radius(i + 1, CatCoat::MaineCoon);
            for sign in [-1., 1.] {
                let fringe = sideways * sign;
                self.lock(
                    start + fringe * (0.55 * radius),
                    b.tail[i + 1] + axes.z_axis * (2. + sign * 1.1) + fringe * (radius + 0.95),
                    0.42 * radius,
                    Part::Tail,
                    (i as f32 + 1.) / 12.,
                );
            }
        }
        let neck = b.head.lerp(b.chest, 0.62);
        self.ellipsoid(neck, Mat3::from_diagonal(Vec3::splat(19.2)), Part::Ruff, 1.);
        mane(b, |root, end, radius| {
            self.lock(root, end, radius, Part::Ruff, 0.);
        });
    }
}

// The short cheek tufts stay with the skull. The longer layers drape over
// the shoulder and breast, folding back towards the chest as the chin drops.
// A few broad, rounded points keep the silhouette legible at desktop size.
fn mane(b: &Skeleton, mut lock: impl FnMut(Vec3, Vec3, f32)) {
    let chest = b.head_axes.inverse() * (b.chest - b.head);
    let hanging = smooth((-chest.y - 8.) / 11.);
    let at = |offset| b.head + b.head_axes * offset;
    let drape = |offset: Vec3| {
        let tip = chest + offset;
        at(vec3(tip.x, tip.y.min(-16.), tip.z))
    };
    for side in [-1., 1.] {
        let mirror = vec3(side, 1., 1.);
        for (root, end, radius) in [
            (vec3(19., 1., 5.), vec3(30., -2., 3.), 6.4),
            (vec3(18., -3., 7.), vec3(32., -10., 6.), 7.7),
            (vec3(16., -7., 8.), vec3(29., -17.5, 7.), 7.4),
            (vec3(13., -10., 8.), vec3(23., -19.5, 9.), 6.9),
        ] {
            lock(at(mirror * root), at(mirror * end), radius);
        }
        // Layers fan around the neck, from the nape to the sideburns.
        for (root, tip, radius) in [
            (vec3(10., 0., -13.), vec3(15., 3., -19.), 8.),
            (vec3(17., -5., -8.), vec3(22., -1., -12.), 8.3),
            (vec3(19., -7., -2.), vec3(27., -1., -2.), 7.3),
            (vec3(18., -9., 4.), vec3(23., -6., 5.), 7.4),
            (vec3(14., -11., 7.), vec3(18., -7., 9.), 7.3),
        ] {
            let reach = tip.with_y(tip.y * hanging);
            lock(at(mirror * root), drape(mirror * reach), radius);
        }
    }
    // Stagger the long points below the chin, towards the front of the breast.
    for (i, fall) in [6., 12., 17., 12., 6.].into_iter().enumerate() {
        let u = (i as f32 - 2.) / 2.;
        let root = vec3(13. * u, -15. - 2. * u.abs(), 9.5 - 4. * u * u);
        let end = vec3(
            14. * u - 0.8,
            -fall * hanging,
            18. - 5. * u * u - 6. * (1. - hanging),
        );
        lock(at(root), drape(end), 7.7);
    }
}

fn band(d: f32, radius: f32, feather: f32) -> f32 {
    smooth(0.5 + (radius - d.abs()) / feather)
}

// Parallel-transport a transverse axis from the tail base to its tip.
// Projecting onto the head or camera axes would move the fur as the cat turns.
pub(super) struct CoatSpace {
    pub(super) ear_inverse: [Mat3; 2],
    pub(super) tail_frame: [Mat3; 13],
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
        let lining = smooth((8.7 - 7.7 * t * t - x.abs()) * 0.58)
            * smooth((v.y - 2.) * 0.29)
            * smooth((23. - v.y) * 0.45)
            * shell;
        let pink = vec3(216., 144., 140.).lerp(vec3(255., 208., 200.), smooth((v.y - 4.) / 15.));
        fur = fur.lerp(pink, lining);
        // Two pale, swept points inside each ear.
        let fan = (12. - 0.22 * (x + 1.).powi(2)).max(9.5 - 0.23 * (x - 4.).powi(2));
        let white = if along < 0. {
            0.92
        } else {
            shell * smooth((fan - v.y + 0.8) / 1.6)
        };
        self.base
            .lerp(fur.lerp(PEARL, white), smooth((v.y + 1.7) / 8.))
    }

    fn silver_face(&self, local: Vec3) -> Vec3 {
        let x = local.x.abs();
        let y = local.y;
        let z = local.z;
        let front = smooth((z - 1.) * 0.12);
        let mut fur = MIST.lerp(self.base, 0.08 + 0.78 * smooth((y + 2.) / 16.));

        // Three tapered silver markings crest the brow, then fade into the nape.
        let rise = smooth((y - 5.) / 13.);
        let crown = band(x, 0.65 + 1.43 * rise, 1.46) * smooth((y - 4.) / 2.8);
        let temple = band(x - 5.8 - rise * 3.4, 0.6 + 1.5 * rise, 1.65) * smooth((y - 6.4) / 3.);
        let mark = crown.max(temple) * smooth((z + 13.) / 13.);
        fur = fur.lerp(CHARCOAL, mark * 0.56);

        // Narrow cream rims follow the eyes. The dark tear lines and
        // temples join the corners without crossing the light cheek fur.
        let eye = vec2((x - 9.5) / 6.4, (y - 1. - 0.2 * (x - 9.5)) / 5.15);
        let rim = smooth((1.28 - eye.length()) * 4.8) * front;
        let cheek = y - 0.22 * (x - 14.) + 0.14 * (z - 18.);
        let line = band(cheek - 2.2, 1.22, 1.53).max(0.68 * band(cheek + 3.8, 1.24, 1.7));
        fur = fur.lerp(
            SMOKE,
            0.27 * band(cheek + 4., 3.8, 5.) * smooth((x - 4.) / 10.) * front,
        );
        fur = fur.lerp(PEARL, rim);
        fur = fur.lerp(
            CHARCOAL,
            line * smooth((x - 13.) / 3.) * smooth((z + 3.) / 11.) * 0.54,
        );

        // Long shaded bridge, pale whisker pads and an ivory chin.
        let bridge = x - 4.4 - y * 0.17;
        let side = band(bridge, 0.68, 2.3) * smooth((2. - y) / 3.);
        let shaft = smooth((5. - x) / 3.5) * smooth((5. - y) / 10.);
        let lower = front * smooth((y + 10.5) / 3.);
        fur = fur.lerp(vec3(151., 134., 128.), shaft * lower);
        fur = fur.lerp(CHARCOAL, side * lower * 0.7);
        let muzzle = vec2((x - 7.) / 8.1, (y + 10.9) / 6.7);
        let pad = smooth((1.16 - muzzle.length()) * 1.65);
        let bib = smooth((-y - 6.) / 8.);
        let white = pad.max(bib) * smooth((bridge + 1.8) / 3. + bib) * front;
        let jaw = smooth((-y - 11.) / 8.) * front;
        let chin = band(y + 13.7, 0.6, 2.7) * band(x, 6., 6.) * front;
        let plane = fur.lerp(PEARL, white) - 20. * jaw - 23. * chin;
        let bridge = smooth((y + 8. - 0.2 * x) * 0.4) * smooth((5. - x) / 2.);
        let pads = PEARL.lerp(vec3(178., 158., 152.), bridge) - 19. * smooth((-y - 11.5) * 0.4);
        plane.lerp(pads, smooth((z - 19.) / 3.))
    }

    fn ruff(&self, v: Vec3) -> Vec3 {
        let x = v.x.abs();
        let y = v.y;
        // The bib has two scalloped layers. The shorter one wraps the cheeks
        // and the longer one reaches the breast, leaving a soft silver hem.
        let bib = (-24. + 0.21 * x * x)
            .min(-21. + 0.16 * (x - 8.).powi(2))
            .min(-18. + 0.13 * (x - 15.).powi(2))
            .min(-14. + 0.09 * (x.min(25.) - 22.).powi(2));
        let collar = smooth((y - bib + 0.3 * v.z) / 1.8) * smooth((v.z + 7.) / 13.);
        let cape = smooth((x - 3. - v.z * 0.52) / 22.);
        let silver = MIST.lerp(self.base, smooth((y + 22.) / 20.));
        let hem = smooth((-y - 22. + 0.5 * x) / 11.);
        PEARL
            .lerp(silver, 0.41 + 0.58 * cape)
            .lerp(PEARL, 0.96 * collar)
            - 21. * hem
            + 14. * smooth((-y - 32. + 0.7 * x) / 5.)
    }

    // A single boundary in head space, shared by the head and the ruff.
    // Otherwise the cheek can show through as a grey spot between tufts.
    fn face_and_ruff(&self, v: Vec3) -> Vec3 {
        let cheek = smooth((v.x.abs() - 13.) / 9.);
        let join =
            smooth((1.21 - (v / SKULL).length()) * 5.) * smooth((v.y + 16. - cheek * 9.) * 0.16);
        if join >= 1. {
            self.silver_face(v)
        } else if join <= 0. {
            self.ruff(v)
        } else {
            self.ruff(v).lerp(self.silver_face(v), join)
        }
    }

    fn mantle(&self, pos: Vec3, height: f32) -> Vec3 {
        let b = self.b;
        let axis = (b.chest - b.pelvis).normalize_or(Vec3::Z);
        let v = pos - b.pelvis;
        let length = v.dot(axis);
        let x = v.dot(b.back.cross(axis)).abs();
        let dorsal = band(x, 4., 3.).max(band(x - 11. + 0.13 * length, 2.4, 3.));
        let back = dorsal * smooth((height - 5.) / 10.);
        let curve = height - 0.03 * (length - 12.).powi(2);
        let marble = band(curve - 1., 2.3, 2.8) * smooth((x - 8.) / 6.);
        let belly = smooth((1. - height) / 9.);
        self.base
            .lerp(CHARCOAL, 0.53 * back.max(marble * 0.79))
            .lerp(PEARL, belly)
    }

    fn stockings(&self, i: usize, pos: Vec3) -> Vec3 {
        let leg = &self.b.legs[i];
        let axis = (leg.shoulder - leg.paw).normalize_or_zero();
        let offset = pos - leg.paw;
        let u = offset.dot(axis);
        let cross = offset.dot(leg.toe_dir.cross(axis));
        let outside = if i.is_multiple_of(2) { -cross } else { cross };
        // Keep the white sock on the paw when the knee folds up beside it.
        let h = u.max(offset.length() - 5.);
        // The tabby marks wrap only part way around each leg, fading into
        // white on the inside. Leave a wider silver break above the sock.
        let sweep = h - 0.43 * outside - 0.029 * outside * outside;
        let stripe = (0.74 * band(sweep - 8.4, 1.45, 2.3)).max(band(
            sweep - 15.7 - 0.15 * outside,
            2.35,
            2.6,
        )) * smooth((outside + 5.3) / 8.);
        let fur = MIST
            .lerp(self.base, smooth(u / 17.))
            .lerp(CHARCOAL, 0.49 * stripe);
        let sock = smooth(((if i < 2 { 7. } else { 9. }) - h - 0.38 * outside) / 2.5);
        let toe = (pos - leg.foot).dot(leg.toe_dir);
        let seam = band(cross.abs() - 1.5, 0.24, 0.8) * smooth((toe - 3.6) / 3.) * sock;
        let fur = fur.lerp(PEARL, sock) - 33. * seam;
        let join = smooth((u - leg.paw.distance(leg.shoulder) + 9.) / 10.);
        fur.lerp(PEARL, if i < 2 { 0.82 * join } else { 0.34 * join })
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
        let u = (length - 0.25 * v.x + 0.33 * v.y.abs()) / PLUME_LENGTH;
        let dark = (0.61 * band(u - 0.39, 0.09, 0.072)).max(smooth((u - 0.67) / 0.075));
        self.base.lerp(CHARCOAL, 0.08 + 0.61 * dark) + 0.75 * v.y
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
            Part::Head | Part::Ruff => self.face_and_ruff(local),
            Part::Body => self.mantle(pos, height),
            Part::Leg(i) => self.stockings(i, pos),
            Part::Tail => self.plume(frame, pos, pixel.along),
        };
        color.lerp(SMOKE, (1. - smooth(pixel.edge / 1.45)) * 0.42)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posed(action: CatAction, progress: f32, yaw: f32) -> (Skeleton, Surface) {
        let mut state = cat_core::CatWorld::new(Default::default()).snapshot();
        state.action = action;
        state.action_progress = progress;
        state.coat = CatCoat::MaineCoon;
        state.yaw = yaw;
        let pose = Animator::default().update(&state, 1.);
        let bones = Skeleton::solve(&pose, state.coat);
        let mut layer = Surface::new();
        layer.draw(
            &mut Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE).unwrap(),
            &bones,
            &pose,
            state.coat,
        );
        (bones, layer)
    }

    #[test]
    fn the_mane_covers_the_neck_and_drapes_past_the_chest() {
        for yaw in [FRAC_PI_2, FRAC_PI_2 + 0.47, FRAC_PI_2 + 0.97] {
            let (bones, layer) = posed(CatAction::Sit, 0.16, yaw);
            let chest = screen(bones.chest);
            let mid = screen(bones.head.lerp(bones.chest, 0.5));
            for y in mid.y as usize..(chest.y + PIXELS * 8.) as usize {
                let row = &layer.field[y * SIDE..(y + 1) * SIDE];
                let has_mane = row.iter().enumerate().any(|(x, p)| {
                    (x as f32 - chest.x).abs() < 9. * PIXELS && p.part == Part::Ruff && p.edge > 0.
                });
                assert!(has_mane, "mane gap at y={y}, yaw={yaw}");
            }
        }
    }

    #[test]
    fn maine_muzzle_projects_beyond_the_skull_in_profile() {
        for yaw in [0., std::f32::consts::PI] {
            let (bones, layer) = posed(CatAction::Idle, 0.1, yaw);
            for y in [-7., -11.] {
                let p = screen(bones.head + bones.head_axes * vec3(0., y, SKULL.z + 4.));
                let px = layer.field[p.y as usize * SIDE + p.x as usize];
                assert!(
                    px.part == Part::Head && px.edge > 0.,
                    "flat muzzle at {yaw}, {y}"
                );
            }
        }
    }

    #[test]
    fn the_mane_leaves_the_muzzle_and_raised_paws_visible() {
        let (bones, layer) = posed(CatAction::PawBoth, 0.25, FRAC_PI_2);
        let part = |v| {
            let p = screen(v);
            layer.field[p.y as usize * SIDE + p.x as usize].part
        };
        assert!(part(bones.head + bones.head_axes * vec3(0., -9., 19.)) == Part::Head);
        for i in 0..2 {
            assert!(part(bones.legs[i].foot) == Part::Leg(i));
        }
    }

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
