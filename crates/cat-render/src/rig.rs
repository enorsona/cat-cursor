//! Sample local motion, solve the skeleton and project it onto a transparent
//! sticker. The origin is the point on the floor between the four paws.
use std::f32::consts::{FRAC_PI_2, TAU};

use cat_core::{CatAction, CatCoat, ELEV_SIN, MODEL_SCALE, RenderState};
use glam::{Mat3, Vec2, Vec3, vec2, vec3};
use tiny_skia::Pixmap;

use crate::model::{Body, Pose};
use crate::pose::sample;
use crate::safe_area::Frame;

mod contacts;
mod effects;
mod gpu;
mod surface;
pub(crate) use gpu::GpuCatRig;
use surface::Surface;

pub const RIG_LOGICAL_SIZE: f32 = 224.0;
pub const RIG_TEX_SIZE: u32 = (RIG_LOGICAL_SIZE * 2.) as u32;
pub const GROUND_Y: f32 = 164.0;
const PIXELS: f32 = 2. * MODEL_SCALE;
const CENTER: Vec2 = vec2(RIG_TEX_SIZE as f32 * 0.5, GROUND_Y * 2.);
const ELEV_COS: f32 = 0.927_183_9;
const SKULL: Vec3 = vec3(26., 20., 21.5);

// The Maine Coon's muzzle and its facial marks use the same head-local
// landmarks. Positive Z points forwards, towards the tip of the nose.
const NOSE_TIP: Vec3 = vec3(0., -6.65, 28.1);
const NOSE_RADII: Vec3 = vec3(3., 1.9, 1.8);
const PAD_RADII: Vec3 = vec3(7.1, 5.35, 7.35);

fn whisker_pad(sign: f32) -> Vec3 {
    vec3(4.15 * sign, -9.75, 20.1)
}

fn project(world: Vec3) -> Vec3 {
    vec3(
        world.x,
        ELEV_SIN * world.z - ELEV_COS * world.y,
        ELEV_COS * world.z + ELEV_SIN * world.y,
    )
}

fn screen(world: Vec3) -> Vec2 {
    CENTER + project(world).truncate() * PIXELS
}

fn smooth(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn rotation(yaw: f32, pitch: f32, roll: f32) -> Mat3 {
    Mat3::from_rotation_y(yaw) * Mat3::from_rotation_x(pitch) * Mat3::from_rotation_z(roll)
}

#[derive(Default)]
struct Animator {
    contacts: contacts::Contacts,
    last: Option<(CatAction, f32, Pose)>,
    transition: Option<(Pose, f32, f32)>,
}

impl Animator {
    fn update(&mut self, s: &RenderState, scale: f32) -> Pose {
        let mut dt = 0.;
        let mut p = sample(s);
        if s.coat == CatCoat::MaineCoon {
            // Carry the raised plume beside the ears when seen head-on.
            // In profile let it extend behind the rump.
            let raised = smooth((p.tail.lift - 0.3) / 0.55)
                * smooth((1.5 - p.tail.side.abs()) / 0.8)
                * (0.25 + 0.75 * s.yaw.sin().powi(2))
                * p.tail.ground;
            p.tail.lift -= 0.37 * raised;
            p.tail.curl_up -= 0.23 * raised;
            p.tail.side = p.tail.side * (1. - 0.4 * raised) + 0.65 * raised;
            p.tail.curl_side =
                p.tail.curl_side * (1. - 0.4 * raised) + 0.72 * raised - 0.43 * p.fx.zzz;
            p.head.pitch -= 0.17;
        }
        // Blend in model space only. Interpolating screen angles here would
        // fight the controller on quick reversals or after a complete spin.
        if let Some((action, time, previous)) = self.last {
            dt = s.total_time - time;
            if !(0.0..=0.25).contains(&dt) {
                dt = 0.;
                self.transition = None;
            } else if action != s.action {
                use CatAction::*;
                let duration = match (action, s.action) {
                    (_, Sit | Loading) => 0.34,
                    (Roll, _) => 0.26,
                    (_, PawLeft | PawRight | PawBoth) => 0.055,
                    (_, Sleep | WakeUp) => 0.05,
                    (_, Roll) => 0.15,
                    (Walk | Run, Idle) => 0.17,
                    _ => 0.12,
                };
                self.transition = Some((previous, time, duration));
            }
        }
        if let Some((from, start, duration)) = self.transition {
            let weight = (s.total_time - start) / duration;
            if weight >= 1. {
                self.transition = None;
            } else {
                let fx_phase = p.fx.phase;
                p = from.lerp(p, smooth(weight));
                p.fx.phase = fx_phase;
            }
        }
        self.last = Some((s.action, s.total_time, p));

        // Shift weight through the spine without rotating planted feet.
        let follow = match s.action {
            CatAction::Idle
            | CatAction::Walk
            | CatAction::Run
            | CatAction::PawLeft
            | CatAction::PawRight
            | CatAction::PawBoth => 1.,
            CatAction::Sit | CatAction::Loading => 0.25,
            _ => 0.,
        };
        let lean = s.bank_roll * follow;
        let lag = s.body_pitch * follow;
        p.pelvis.x += lean * 4.;
        p.chest.x += lean * 8.;
        p.head.x += lean * 12.;
        p.head.roll -= lean * 0.35 + s.head_yaw * 0.12 * follow;
        p.head.yaw += s.head_yaw * follow;
        p.head.pitch += lag * 0.65;
        p.head.z += lag * 24.;
        p.chest.z += lag * 14.;
        p.pelvis.z += lag * 8.;
        p.head.y -= lag.abs() * 5.;
        for ear in &mut p.ears {
            ear.pitch += (-lag).max(0.) * 0.6;
        }
        p.tail.side += s.tail_sway * follow * 0.45;
        p.tail.curl_side += s.tail_sway * follow;
        p.tail.curl_up += lag;
        p.eyes.look_x += s.eye_look.0 * follow;
        p.eyes.look_y += s.eye_look.1 * follow;
        p.eyes.open *= s.eye_open;
        p.root.yaw += FRAC_PI_2 - s.yaw;
        p.root.y += s.lift;
        p.shadow.scale *= 1. - 0.012 * s.lift;
        p.shadow.alpha *= 1. - 0.015 * s.lift;
        self.contacts.apply(s, &mut p, MODEL_SCALE * scale, dt);
        p
    }
}

struct Limb {
    shoulder: Vec3,
    knee: Vec3,
    paw: Vec3,
    foot: Vec3,
    toe_dir: Vec3,
}

struct Skeleton {
    pelvis: Vec3,
    chest: Vec3,
    back: Vec3,
    upright: f32,
    neck: Vec3,
    head: Vec3,
    head_axes: Mat3,
    legs: [Limb; 4],
    tail: [Vec3; 13],
}

impl Skeleton {
    fn solve(p: &Pose, coat: CatCoat) -> Self {
        let r = p.root;
        let rotation_root = rotation(r.yaw, r.pitch, r.roll);
        let stretch = r.squash.clamp(0.4, 2.);
        let girth = stretch.sqrt().recip();
        let axes = rotation_root * Mat3::from_diagonal(vec3(girth, stretch, girth));
        let position = |b: Body| vec3(b.x, b.y, b.z);
        let hip = position(p.pelvis);
        let shoulder = position(p.chest);
        let pivot = Vec3::Y * r.pivot_y;
        let mut origin = vec3(r.x, r.y, r.z) + pivot - rotation_root * pivot;
        // During a somersault the pivot moves, the floor does not.
        let bottom = origin.y + (axes * hip).y.min((axes * shoulder).y);
        origin.y += (r.y + 8. - bottom).max(0.);
        let world = |v: Vec3| origin + axes * v;
        let spine = (shoulder - hip).normalize_or(Vec3::Z);
        let upright = smooth((spine.y - 0.05) / 0.8);
        let forward = vec3(
            shoulder.x - hip.x,
            0.,
            (shoulder.z - hip.z).max(-6.) + 9. + 6. * upright,
        )
        .normalize_or(Vec3::Z);
        let side = Vec3::Y.cross(forward);
        let back = spine.cross(side).normalize_or(Vec3::Y);
        let h = p.head;
        let head_scale = if coat == CatCoat::MaineCoon {
            0.92
        } else {
            0.8
        };
        let head_axes = axes * rotation(h.yaw, h.pitch, h.roll) * head_scale;
        let mut head = world(shoulder.lerp(vec3(h.x, h.y, h.z), 0.85));
        let head_radius = (head_axes.row(1) * SKULL).length();
        head.y = head.y.max(r.y + head_radius);

        let legs = std::array::from_fn(|i| {
            let front = i < 2;
            let sign = if i % 2 == 0 { 1. } else { -1. };
            let (joint, spread, drop, advance, roll, lengths) = if front {
                (
                    shoulder,
                    8.6,
                    5. + upright,
                    1. + 9.5 * upright,
                    p.chest.roll,
                    (10.5, 10.5),
                )
            } else {
                (
                    hip,
                    9.2 + 2. * upright,
                    5. - 4. * upright,
                    2.5 * upright,
                    p.pelvis.roll,
                    (11.5, 11.),
                )
            };
            let local = Mat3::from_rotation_z(roll) * vec3(sign * spread, -drop, advance);
            let base = joint + side * local.x + Vec3::Y * local.y + forward * local.z;
            let leg = p.legs[i];
            let target = vec3(leg.x, leg.y + 4.6, leg.z);
            let direction = (target - base).normalize_or(Vec3::NEG_Y);
            let pole = direction.cross(side) * if front { -1. } else { 1. } + side * (0.28 * sign);
            let (knee, paw) = two_bone_ik(base, target, lengths, pole);
            let up = smooth((leg.y - 4.) / 12.);
            let dangling = ((paw - knee).normalize_or_zero()
                + forward * if front { 0.9 } else { 0. })
            .normalize_or(forward);
            let toes = (forward + side * (0.06 * sign))
                .lerp(dangling, up * 0.85)
                .lerp(vec3(0., -1., -0.25), leg.curl * 0.8)
                .normalize_or(forward);
            Limb {
                shoulder: world(base.lerp(joint, 0.22)),
                knee: world(knee),
                paw: world(paw),
                foot: world(paw + toes * 1.8 - Vec3::Y * 0.2),
                toe_dir: rotation_root * toes,
            }
        });
        let base = hip - spine * (9. + upright) - forward * (3. + 7. * upright)
            + back * (3. * (1. - upright));
        Self {
            pelvis: world(hip),
            chest: world(shoulder),
            back: rotation_root * back,
            upright,
            neck: world(shoulder + spine * 6.),
            head,
            head_axes,
            legs,
            tail: solve_tail(p, world(base), rotation_root, forward, coat),
        }
    }
}

fn two_bone_ik(base: Vec3, target: Vec3, (a, b): (f32, f32), pole: Vec3) -> (Vec3, Vec3) {
    let axis = target - base;
    let dir = axis.normalize_or(Vec3::NEG_Y);
    let span = (a + b) * 0.985;
    let d = axis.length().clamp((a - b).abs() + 0.5, span * 1.7);
    let stretch = (d / span).max(1.);
    let a = a * stretch;
    let b = b * stretch;
    let along = ((a * a - b * b + d * d) / (2. * d)).clamp(-a, a);
    let bend = (pole - dir * dir.dot(pole)).normalize_or_zero();
    (
        base + dir * along + bend * (a * a - along * along).max(0.).sqrt(),
        base + dir * d,
    )
}

const PLUME_LENGTH: f32 = 63.;

fn tail_radius(i: usize, coat: CatCoat) -> f32 {
    let t = i as f32 / 12.;
    if coat == CatCoat::MaineCoon {
        // The plume widens beyond the base and tapers towards a dark tip.
        5.2 + 5.4 * (t * std::f32::consts::PI).sin() - 1.95 * t * t
    } else {
        4.5 - 2.8 * t.powf(0.9)
    }
}

fn solve_tail(p: &Pose, base: Vec3, axes: Mat3, forward: Vec3, coat: CatCoat) -> [Vec3; 13] {
    let t = p.tail;
    let (s, c) = t.lift.sin_cos();
    let frame = axes * Mat3::from_rotation_y(-t.side);
    let mut tangent = frame * (Vec3::Y * s - forward * c);
    let mut normal = frame * (Vec3::Y * c + forward * s);
    let length = if coat == CatCoat::MaineCoon {
        PLUME_LENGTH
    } else {
        52.
    } / 12.;
    let mut points = [base; 13];
    let mut previous_wave = 0.;
    for i in 1..=12 {
        let u = i as f32 / 12.;
        let wave = t.wave * (t.phase - 3.6 * u).sin() * (0.15 + 0.85 * u);
        let turn = (t.curl_side / 12. + wave - previous_wave).clamp(-1.2, 1.2);
        previous_wave = wave;
        let right = tangent.cross(normal);
        tangent = tangent * turn.cos() + right * turn.sin();
        let (sin, cos) = (t.curl_up / 12.).sin_cos();
        let mut dir = tangent * cos + normal * sin;
        normal = normal * cos - tangent * sin;
        let floor = p.root.y + tail_radius(i, coat);
        let rise = ((floor - points[i - 1].y) / length).clamp(-1., 1.);
        if t.ground > 0. && dir.y < rise {
            let horizontal = vec3(dir.x, 0., dir.z).normalize_or(Vec3::Z);
            let grounded = horizontal * (1. - rise * rise).sqrt() + Vec3::Y * rise;
            dir = dir.lerp(grounded, t.ground).normalize_or(grounded);
            normal = normal.lerp(Vec3::Y, t.ground);
        }
        tangent = dir.normalize_or(Vec3::Z);
        normal = (normal - tangent * normal.dot(tangent)).normalize_or(Vec3::Y);
        points[i] = points[i - 1] + tangent * length;
    }
    points
}

pub struct ProceduralCatRig {
    animator: Animator,
    surface: Surface,
    output: Pixmap,
}

impl Default for ProceduralCatRig {
    fn default() -> Self {
        Self::new()
    }
}

impl ProceduralCatRig {
    pub fn new() -> Self {
        Self {
            animator: Animator::default(),
            surface: Surface::new(),
            output: Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE).expect("cat pixmap"),
        }
    }

    pub fn render_frame(&mut self, state: &RenderState) -> &[u8] {
        self.render_scaled(state, 1.).0
    }

    pub(super) fn reset_motion(&mut self) {
        self.animator = Animator::default();
    }

    pub(super) fn render_scaled(&mut self, state: &RenderState, scale: f32) -> (&[u8], Frame) {
        // The GPU shader samples straight RGBA.
        let frame = self.draw(state, scale, |px| {
            if px[3] != 255 {
                let scale = 255. / px[3] as f32;
                for c in &mut px[..3] {
                    *c = (*c as f32 * scale).round() as u8;
                }
            }
        });
        (self.output.data(), frame)
    }

    #[cfg(any(target_os = "windows", test))]
    pub(super) fn render_bgra(
        &mut self,
        state: &RenderState,
        scale: f32,
    ) -> (tiny_skia::PixmapRef<'_>, Frame) {
        let frame = self.draw(state, scale, |px| px.swap(0, 2));
        (self.output.as_ref(), frame)
    }

    fn draw(&mut self, state: &RenderState, scale: f32, convert: impl Fn(&mut [u8; 4])) -> Frame {
        let p = self.animator.update(state, scale);
        let bones = Skeleton::solve(&p, state.coat);
        self.surface.draw(&mut self.output, &bones, &p, state.coat);
        effects::draw(&mut self.output, &self.surface, &bones, &p, state.coat);
        // Include shadows, outlines and effects in the same pass as pixel conversion.
        const SIDE: usize = RIG_TEX_SIZE as usize;
        let mut first = [SIDE; 2];
        let mut end = [0; 2];
        for (i, px) in self
            .output
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            if px[3] == 0 {
                continue;
            }
            let (x, y) = (i % SIDE, i / SIDE);
            first[0] = first[0].min(x);
            first[1] = first[1].min(y);
            end[0] = end[0].max(x + 1);
            end[1] = end[1].max(y + 1);
            convert(px);
        }
        Frame::Rig { first, end }
    }
}
