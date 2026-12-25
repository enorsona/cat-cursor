//! 猫的局部动作。x 朝猫的左侧，y 向上，z 向前。这里仅采样姿势，
//! 世界朝向、追随惯性和动作切换由外层统一叠加。
use std::f32::consts::{PI, TAU};

use cat_core::{CatAction, RenderState};

use crate::model::*;

const DEG: f32 = PI / 180.0;

fn sin(cycles: f32) -> f32 {
    (TAU * cycles).sin()
}

fn cos(cycles: f32) -> f32 {
    (TAU * cycles).cos()
}

fn swell(cycles: f32) -> f32 {
    0.5 - 0.5 * cos(cycles)
}

fn ramp(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn window(t: f32, start: f32, end: f32, fade: f32) -> f32 {
    ramp(t, start, start + fade) * ramp(t, end, end - fade)
}

fn pulse(t: f32, center: f32, width: f32) -> f32 {
    1.0 - swell(0.5 * ((t - center) / width).clamp(-1.0, 1.0))
}

fn body(x: f32, y: f32, z: f32, roll: f32) -> Body {
    Body {
        x,
        y,
        z,
        roll: roll * DEG,
    }
}

fn head(x: f32, y: f32, z: f32, yaw: f32, pitch: f32, roll: f32) -> Head {
    Head {
        x,
        y,
        z,
        yaw: yaw * DEG,
        pitch: pitch * DEG,
        roll: roll * DEG,
    }
}

fn ear(pitch: f32, splay: f32) -> Ear {
    Ear {
        pitch: pitch * DEG,
        splay: splay * DEG,
    }
}

fn paw(x: f32, y: f32, z: f32, curl: f32) -> Leg {
    Leg { x, y, z, curl }
}

fn stance(front: Leg, rear: Leg) -> [Leg; 4] {
    [
        front,
        Leg {
            x: -front.x,
            ..front
        },
        rear,
        Leg { x: -rear.x, ..rear },
    ]
}

fn tail(lift: f32, curl_up: f32, side: f32, curl_side: f32) -> Tail {
    Tail {
        lift: lift * DEG,
        curl_up: curl_up * DEG,
        side: side * DEG,
        curl_side: curl_side * DEG,
        ground: 1.0,
        ..Default::default()
    }
}

/// 非等间距的单调三次 Hermite 插值。角度关键帧在同一转数内定义，
/// 连续多圈旋转在插值结束后再叠加。
struct Segment<'a> {
    keys: &'a [(f32, Pose)],
    index: usize,
    u: f32,
    impact: Option<f32>,
}

impl Segment<'_> {
    fn sample(&self, field: impl Fn(&Pose) -> f32) -> f32 {
        let k = self.keys;
        let i = self.index;
        let a = field(&k[i].1);
        let b = field(&k[i + 1].1);
        if a == b {
            return a;
        }
        let dt = k[i + 1].0 - k[i].0;
        let slope = |j: usize| {
            if j == 0 || j + 1 == k.len() || self.impact == Some(k[j].0) {
                return 0.0;
            }
            let prev = k[j].0 - k[j - 1].0;
            let next = k[j + 1].0 - k[j].0;
            let here = field(&k[j].1);
            let incoming = (here - field(&k[j - 1].1)) / prev;
            let outgoing = (field(&k[j + 1].1) - here) / next;
            // 方向改变时在极值点停下，其余位置取时长加权的调和平均斜率。
            if incoming * outgoing <= 0.0 {
                0.0
            } else {
                3.0 * (prev + next)
                    / ((prev + 2.0 * next) / incoming + (2.0 * prev + next) / outgoing)
            }
        };
        let m0 = slope(i) * dt;
        let m1 = if self.impact == Some(k[i + 1].0) {
            // 落爪、摔倒时加速到接触点，下一段再从静止开始缓冲。
            2.0 * (b - a)
        } else {
            slope(i + 1) * dt
        };
        let u = self.u;
        a + (b - a) * ramp(u, 0.0, 1.0) + u * (1.0 - u) * ((1.0 - u) * m0 - u * m1)
    }
}

/// 主骨骼先动，头、耳朵和尾巴依次跟上。
fn sequence(t: f32, keys: &[(f32, Pose)], impact: Option<f32>, delays: [f32; 3]) -> Pose {
    let at = |delay: f32| {
        let time = if delay > 0.0 {
            t - delay * window(t, 0.0, 1.0, delay * 3.0)
        } else {
            t
        };
        let next = keys
            .partition_point(|&(phase, _)| phase <= time)
            .clamp(1, keys.len() - 1);
        let (a, b) = (keys[next - 1].0, keys[next].0);
        Segment {
            keys,
            index: next - 1,
            u: ((time - a) / (b - a)).clamp(0.0, 1.0),
            impact,
        }
    };
    let main = at(0.0);
    let mut p = Pose::default();
    macro_rules! track {
        ($s:expr, $($joint:ident.$field:ident),+) => {{
            let segment = $s;
            $(p.$joint.$field = segment.sample(|key| key.$joint.$field);)+
        }};
    }
    track!(
        &main,
        root.x,
        root.y,
        root.z,
        root.roll,
        root.yaw,
        root.squash,
        pelvis.x,
        pelvis.y,
        pelvis.z,
        pelvis.roll,
        chest.x,
        chest.y,
        chest.z,
        chest.roll,
        eyes.open,
        shadow.scale
    );
    track!(
        at(delays[0]),
        head.x,
        head.y,
        head.z,
        head.pitch,
        head.yaw,
        head.roll
    );
    track!(
        at(delays[2]),
        tail.lift,
        tail.side,
        tail.curl_up,
        tail.curl_side
    );
    let ears = at(delays[1]);
    p.ears = std::array::from_fn(|i| Ear {
        pitch: ears.sample(|key| key.ears[i].pitch),
        splay: ears.sample(|key| key.ears[i].splay),
    });
    p.legs = std::array::from_fn(|i| Leg {
        x: main.sample(|key| key.legs[i].x),
        y: main.sample(|key| key.legs[i].y),
        z: main.sample(|key| key.legs[i].z),
        curl: main.sample(|key| key.legs[i].curl),
    });
    p
}

fn idle(t: f32) -> Pose {
    let breath = swell(2.0 * t);
    let sway = sin(t);
    let mut p = Pose {
        pelvis: body(0.7 * sway, 28.0 + 0.5 * breath, -16.5, 0.0),
        chest: body(0.7 * sway, 29.5 + 0.9 * breath, 14.0, 0.0),
        head: head(
            0.9 * sway,
            53.0 + 1.4 * swell(2.0 * t - 0.08),
            23.0,
            6.0 * pulse(t, 0.62, 0.2),
            0.0,
            4.0 * pulse(t, 0.62, 0.22),
        ),
        tail: tail(
            50.0,
            55.0 + 8.0 * sin(2.0 * t - 0.2),
            14.0 * sway,
            30.0 * sin(t - 0.14),
        ),
        ..Default::default()
    };
    p.eyes.open = 1.0 - pulse(t, 0.30, 0.035);
    let twitch = pulse(t, 0.545, 0.022) + 0.7 * pulse(t, 0.6, 0.022);
    p.ears[0] = ear(14.0 * twitch, 24.0 * twitch);
    p
}

/// 支撑期足端匀速后移。摆动期用首尾速度相同的三次曲线向前收脚，
/// 前半段先卷爪，后半段才伸爪落地。
fn gait(t: f32, run: bool, stride_scale: f32) -> Pose {
    let stride_scale = stride_scale.max(1.0);
    let (offsets, stride, duty) = if run {
        ([0.51, 0.43, 0.0, 0.07], 100.0, 0.27)
    } else {
        ([0.25, 0.75, 0.0, 0.5], 40.0, 0.62)
    };
    let legs = std::array::from_fn(|i| {
        let front = i < 2;
        let u = (t - offsets[i]).rem_euclid(1.0);
        let swing = ((u - duty) / (1.0 - duty)).max(0.0);
        let (reach, width, height) = match (run, front) {
            (true, true) => (22.0, 7.5, 13.0),
            (true, false) => (-16.0, 9.0, 12.0),
            (false, true) => (17.0, 8.6 - 1.4 * sin(0.5 * swing), 10.5),
            (false, false) => (-17.0, 8.6 - 1.4 * sin(0.5 * swing), 9.0),
        };
        let arc = sin(0.5 * swing.powf(0.85)).max(0.0);
        let advance = 0.5 * duty - u + ramp(swing, 0.0, 1.0);
        let curl = sin(0.5 * swing.powf(0.7)).powi(2);
        paw(
            if i % 2 == 0 { width } else { -width },
            height * arc.powf(1.25),
            reach + advance * stride * stride_scale,
            curl * if run { 0.9 } else { 0.8 },
        )
    });
    let mut p = Pose {
        legs,
        ..Default::default()
    };
    let beat = 2.0 * t;
    if run {
        let extend = cos(t - 0.36);
        let lift = 0.5 + 0.5 * cos(beat - 0.74);
        p.pelvis = body(
            0.0,
            26.0 + 4.0 * lift + 4.5 * cos(t - 0.86),
            -16.0 - 4.5 * extend,
            0.0,
        );
        p.chest = body(
            0.0,
            27.0 + 4.0 * lift + 4.0 * cos(t - 0.3),
            14.0 + 5.0 * extend,
            0.0,
        );
        p.head = head(
            0.0,
            47.0 + 4.0 * lift + 2.6 * extend,
            27.0 + 5.0 * extend,
            0.0,
            7.0 - 6.0 * cos(t - 0.42),
            0.0,
        );
        p.ears = [ear(18.0 + 7.0 * cos(t - 0.62), 6.0); 2];
        p.tail = tail(
            20.0 + 13.0 * cos(t - 0.16),
            12.0 + 28.0 * cos(t - 0.42),
            5.0 * sin(t),
            10.0 * sin(t - 0.15),
        );
        p.tail.wave = 0.1;
        p.tail.phase = -TAU * t;
        p.shadow.scale = 1.0 - 0.1 * lift;
        p.shadow.alpha = 1.0 - 0.15 * lift;
    } else {
        let hind = cos(t - 0.31);
        let fore = cos(t - 0.56);
        let bob = 1.3 * cos(beat - 0.62);
        p.pelvis = body(1.6 * hind, 27.4 + bob, -16.5, 6.0 * hind);
        p.chest = body(1.4 * fore, 29.0 - bob, 14.0, 5.0 * fore);
        p.head = head(
            cos(t - 0.62),
            52.0 + 1.2 * cos(beat - 1.28),
            24.5 + 0.8 * cos(beat - 0.3),
            0.0,
            3.0 + 2.2 * cos(beat - 0.2),
            -2.0 * cos(t - 0.6),
        );
        p.ears = [ear(5.0 + 3.0 * cos(beat - 0.45), 0.0); 2];
        p.tail = tail(
            48.0 + 4.0 * cos(beat - 0.8),
            62.0 + 9.0 * cos(beat - 1.05),
            12.0 * cos(t - 0.45),
            30.0 * cos(t - 0.68),
        );
    }
    p
}

fn seated() -> Pose {
    Pose {
        pelvis: body(0.0, 14.0, -6.0, 0.0),
        chest: body(0.0, 33.0, 3.5, 0.0),
        head: Head {
            y: 62.5,
            z: 12.0,
            yaw: 0.47,
            pitch: -0.04,
            roll: 0.15,
            ..Default::default()
        },
        legs: stance(paw(7.5, 0.0, 18.0, 0.0), paw(16.0, 0.0, 8.0, 0.0)),
        tail: Tail {
            lift: 0.0,
            curl_up: 0.0,
            side: 2.35,
            curl_side: -2.1,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn sit(t: f32, loading: bool) -> Pose {
    let mut p = seated();
    p.chest.y += swell(2.0 * t) * if loading { 0.8 } else { 0.9 };
    p.head.y += 1.3 * swell(2.0 * t - 0.08);
    p.tail.side += DEG * 4.0 * sin(t);
    p.tail.curl_side += DEG * 16.0 * sin(t - 0.1);
    if loading {
        let left = window(t, 0.12, 0.46, 0.09);
        let right = window(t, 0.58, 0.92, 0.09);
        p.head.x += 1.6 * left - 1.4 * right;
        p.head.roll += DEG * (9.0 * left - 8.0 * right);
        p.ears = [ear(0.0, 5.0 * left), ear(0.0, 5.0 * right)];
        p.eyes.open = 1.0 - pulse(t, 0.53, 0.03);
        p.spinner.alpha = 1.0;
        p.spinner.phase = (0.75 + 4.0 * t).fract();
    } else {
        p.head.x += 0.5 * sin(t);
        p.head.roll += DEG * 3.0 * sin(t);
        p.eyes.open = 1.0 - pulse(t, 0.4, 0.035);
        let flick = pulse(t, 0.7, 0.025);
        p.ears[1] = ear(12.0 * flick, 22.0 * flick);
        p.tail.curl_up += DEG * 14.0 * pulse(t, 0.55, 0.13);
    }
    p
}

fn sleep(t: f32) -> Pose {
    let breath = swell(t);
    let mut p = Pose {
        pelvis: body(6.0, 12.0 + breath, -15.0, 0.0),
        chest: body(-2.0, 12.0 + 1.3 * breath, 5.0, 0.0),
        head: head(4.0, 14.0 + 0.7 * swell(t - 0.08), 22.0, 52.0, 10.0, 14.0),
        ears: [ear(8.0, 6.0), ear(8.0, 4.0)],
        legs: [
            paw(13.0, 0.0, 9.0, 1.0),
            paw(-4.0, 0.0, 16.0, 1.0),
            paw(17.0, 0.0, 1.0, 0.6),
            paw(-9.0, 0.0, -10.0, 0.6),
        ],
        tail: tail(-10.0, 0.0, 84.0, 140.0 + 5.0 * breath),
        ..Default::default()
    };
    p.root.squash += 0.035 * breath;
    p.eyes.open = 0.0;
    p.shadow.scale = 1.05;
    p.ears[0].splay += 14.0 * DEG * (pulse(t, 0.72, 0.03) + 0.6 * pulse(t, 0.79, 0.03));
    p.fx.zzz = 1.0;
    p.fx.phase = t;
    p
}

fn lie_down(t: f32) -> Pose {
    let asleep = sleep(0.0);
    let mut sit = seated();
    sit.head.pitch = 3.0 * DEG;
    let mut nod = sit;
    nod.head.y -= 1.5;
    let mut crouch = Pose {
        pelvis: body(0.0, 11.0, -12.0, 0.0),
        chest: body(0.0, 12.0, 6.0, 0.0),
        head: Head {
            roll: sit.head.roll,
            ..head(0.0, 32.0, 16.0, 8.0, 6.0, 0.0)
        },
        legs: [
            paw(8.0, 0.0, 24.0, 0.0),
            paw(-8.0, 0.0, 24.0, 0.0),
            paw(13.0, 0.0, -5.0, 0.0),
            paw(-12.0, 0.0, -6.0, 0.0),
        ],
        tail: tail(0.0, 0.0, 112.0, 0.0),
        ..sit
    };
    crouch.eyes.open = 0.78;
    let mut tuck = asleep;
    tuck.pelvis.y = 13.0;
    tuck.chest.y = 13.0;
    tuck.head = head(5.0, 22.0, 21.0, 36.0, 2.0, 5.0);
    tuck.tail.curl_side = 100.0 * DEG;
    tuck.eyes.open = 0.08;
    for leg in &mut tuck.legs[..2] {
        leg.z = 19.0;
        leg.curl = 0.6;
    }
    let mut sink = asleep;
    sink.root.squash = 0.95;
    sink.head.y = 13.2;
    let mut p = sequence(
        t,
        &[
            (0.0, idle(0.0)),
            (0.26, sit),
            (0.36, nod),
            (0.58, crouch),
            (0.78, tuck),
            (0.9, sink),
            (1.0, asleep),
        ],
        None,
        [0.02, 0.03, 0.05],
    );
    p.eyes.open *= 1.0 - pulse(t, 0.33, 0.045);
    p.legs[2].y += 3.5 * pulse(t, 0.12, 0.07);
    p.legs[3].y += 3.5 * pulse(t, 0.19, 0.07);
    p.legs[0].y += 3.0 * pulse(t, 0.43, 0.05);
    p.legs[1].y += 3.0 * pulse(t, 0.5, 0.05);
    p.fx.zzz = ramp(t, 0.92, 1.0);
    p
}

fn shake_head(p: &mut Pose, t: f32, start: f32, end: f32, beats: f32) {
    let u = (t - start) / (end - start);
    if !(0.0..1.0).contains(&u) {
        return;
    }
    let amp = DEG * sin(0.5 * u).powf(1.2);
    let beat = beats * u;
    p.head.roll += 15.0 * amp * sin(beat);
    p.head.yaw += 13.0 * amp * sin(beat);
    p.chest.roll += 4.0 * amp * sin(beat - 0.1);
    p.tail.curl_side -= 14.0 * amp * sin(beat - 0.3);
    p.ears[0].splay += 20.0 * amp * (0.6 - sin(beat - 0.16));
    p.ears[1].splay += 20.0 * amp * (0.6 + sin(beat - 0.16));
    p.eyes.open *= 1.0 - 0.95 * window(u, 0.0, 1.0, 0.2);
}

fn wake(t: f32) -> Pose {
    let start = sleep(0.0);
    let end = idle(0.0);
    let mut peek = start;
    peek.head = head(8.0, 24.0, 22.0, 26.0, 0.0, 4.0);
    peek.eyes.open = 0.55;
    let mut alert = peek;
    alert.head.y += 0.6;
    let mut rise = Pose {
        pelvis: body(0.0, 21.0, -14.0, 0.0),
        chest: body(0.0, 19.0, 7.0, 0.0),
        head: head(0.0, 40.0, 18.0, 0.0, 4.0, 0.0),
        legs: stance(paw(10.0, 0.0, 20.0, 0.0), end.legs[2]),
        ..end
    };
    rise.tail.lift = 30.0 * DEG;
    rise.tail.side = 20.0 * DEG;
    rise.tail.curl_side = 30.0 * DEG;
    rise.eyes.open = 0.6;
    let mut bow = Pose {
        pelvis: body(0.0, 32.0, -18.0, 0.0),
        chest: body(0.0, 13.0, 7.0, 0.0),
        head: head(0.0, 27.0, 21.0, 0.0, -8.0, 0.0),
        legs: stance(paw(11.0, 0.0, 38.0, 0.0), paw(11.0, 0.0, -18.0, 0.0)),
        ears: [ear(13.0, 10.0); 2],
        ..end
    };
    bow.tail.lift = 88.0 * DEG;
    bow.tail.curl_up = 55.0 * DEG;
    bow.eyes.open = 0.0;
    let mut stretch = bow;
    stretch.pelvis = body(0.0, 33.5, -19.0, 0.0);
    stretch.chest.y = 11.5;
    stretch.head.y = 25.0;
    stretch.head.pitch = -14.0 * DEG;
    stretch.legs[0].z = 40.0;
    stretch.legs[1].z = 40.0;
    stretch.tail.lift = 96.0 * DEG;
    stretch.tail.curl_up = 40.0 * DEG;
    let mut stand = end;
    stand.pelvis.y = 27.0;
    stand.chest = body(0.0, 31.0, 15.0, 0.0);
    stand.head = head(0.0, 55.0, 24.0, 0.0, -3.0, 0.0);
    stand.eyes.open = 0.35;
    let mut p = sequence(
        t,
        &[
            (0.0, start),
            (0.13, peek),
            (0.2, alert),
            (0.34, rise),
            (0.46, bow),
            (0.6, stretch),
            (0.74, stand),
            (0.9, end),
            (1.0, end),
        ],
        None,
        [0.0, 0.025, 0.035],
    );
    p.fx.zzz = 1.0 - ramp(t, 0.0, 0.09);
    for (i, [a, b, c]) in [[0.27, 0.4, 0.66], [0.31, 0.43, 0.7]]
        .into_iter()
        .enumerate()
    {
        p.legs[i].y += 4.0 * pulse(t, a, 0.05) + 3.0 * pulse(t, b, 0.05) + 5.0 * pulse(t, c, 0.05);
    }
    p.tail.curl_side += 8.0 * DEG * window(t, 0.44, 0.62, 0.05) * (230.0 * t).sin();
    p.eyes.open *= 1.0 - pulse(t, 0.17, 0.03);
    shake_head(&mut p, t, 0.76, 0.93, 3.5);
    p
}

const HIT: f32 = 0.4;

// 蓄力时近侧爪向外大幅挥出，远侧爪从胸前抬起，避免被头部遮住。
fn single_paw(t: f32, side: usize, heading: f32) -> Pose {
    let sign = if side == 0 { 1.0 } else { -1.0 };
    let near = ramp(-sign * heading.sin(), -0.6, 0.6).max(ramp(-heading.cos(), -0.1, 0.6));
    // 分别采样近、远两条轨迹再混合，使拍击速度在转向期间保持平滑。
    let path = |amount| paw_path(t, side, sign, amount);
    if near <= 0.0 || near >= 1.0 {
        path(near)
    } else {
        path(0.0).lerp(path(1.0), near)
    }
}

fn paw_path(t: f32, side: usize, sign: f32, near: f32) -> Pose {
    let rest = idle(0.0);
    let mut wind = Pose {
        pelvis: body(0.0, 21.0, -15.0 + 2.0 * near, 0.0),
        chest: body(-4.0 * sign, 36.0, 2.0 + 5.0 * near, 10.0 * sign),
        head: head(
            -9.0 * sign,
            57.0,
            6.0 + 8.0 * near,
            (4.0 - 2.0 * near) * sign,
            2.0,
            -(14.0 + 2.0 * near) * sign,
        ),
        ears: [ear(10.0, 0.0); 2],
        ..rest
    };
    wind.root.yaw = DEG * 24.0 * sign * near;
    wind.legs[side] = paw(
        sign * (27.0 + 11.0 * near),
        47.0 + 8.0 * near,
        26.0 - 16.0 * near,
        0.15 - 0.05 * near,
    );
    wind.legs[1 - side].z = 16.0;
    wind.tail.side = DEG * -10.0 * sign;
    wind.tail.curl_side = DEG * -24.0 * sign;
    let mut contact = Pose {
        pelvis: body(0.0, 26.5, -12.0, 0.0),
        chest: body(2.0 * sign, 20.5, 18.0, 7.0 * sign),
        head: head(0.0, 39.0, 25.0, 6.0 * sign, 14.0, 5.0 * sign),
        ears: [ear(24.0, 6.0); 2],
        ..rest
    };
    contact.legs[side] = paw(5.0 * sign, 0.0, 40.0, 0.0);
    contact.legs[1 - side].z = 16.0;
    contact.tail.lift = 60.0 * DEG;
    contact.tail.side = 4.0 * sign * DEG;
    contact.tail.curl_side = contact.tail.side;
    let mut settle = contact;
    settle.chest.y -= 0.7;
    settle.head.y -= 1.0;
    settle.legs[side].z += 0.6;
    let mut recover = rest;
    recover.chest = body(0.0, 28.0, 14.5, 0.0);
    recover.head = head(0.0, 50.0, 23.5, 0.0, 4.0, 0.0);
    recover.legs[side] = paw(9.0 * sign, 7.0, 25.0, 0.5);
    sequence(
        t,
        &[
            (0.0, rest),
            (0.24, wind),
            (HIT, contact),
            (0.55, settle),
            (0.76, recover),
            (1.0, rest),
        ],
        Some(HIT),
        [0.0, 0.03, 0.07],
    )
}

fn both_paws(t: f32, heading: f32) -> Pose {
    let rest = idle(0.0);
    let front = |leg| stance(leg, rest.legs[2]);
    let crouch = Pose {
        pelvis: body(0.0, 22.0, -15.0, 0.0),
        chest: body(0.0, 25.0, 9.0, 0.0),
        head: head(0.0, 46.0, 19.0, 0.0, 6.0, 0.0),
        ears: [ear(8.0, 0.0); 2],
        legs: front(paw(11.0, 4.0, 19.0, 0.5)),
        ..rest
    };
    let mut rear = Pose {
        pelvis: body(0.0, 21.0, -13.0, 0.0),
        chest: body(0.0, 43.0, 0.0, 0.0),
        head: head(0.0, 65.0, 6.0, 0.0, -4.0, 0.0),
        ears: [ear(10.0, 8.0); 2],
        legs: front(paw(39.0, 58.0, 9.0, 0.1)),
        tail: tail(25.0, 50.0, 0.0, 0.0),
        ..rest
    };
    rear.eyes.open = 1.12;
    let mut contact = Pose {
        pelvis: body(0.0, 28.0, -11.0, 0.0),
        chest: body(0.0, 19.5, 18.0, 0.0),
        head: head(0.0, 37.0, 26.0, 0.0, 16.0, 0.0),
        ears: [ear(28.0, 10.0); 2],
        legs: front(paw(7.5, 0.0, 40.0, 0.0)),
        ..rest
    };
    contact.tail.lift = 72.0 * DEG;
    contact.tail.curl_side = 0.0;
    let mut settle = contact;
    settle.chest.y -= 0.9;
    settle.head.y -= 1.5;
    let recover = Pose {
        chest: body(0.0, 28.0, 14.5, 0.0),
        head: head(0.0, 50.0, 23.5, 0.0, 4.0, 0.0),
        legs: front(paw(9.5, 6.0, 25.0, 0.5)),
        ..rest
    };
    let mut p = sequence(
        t,
        &[
            (0.0, rest),
            (0.07, crouch),
            (0.27, rear),
            (HIT, contact),
            (0.56, settle),
            (0.78, recover),
            (1.0, rest),
        ],
        Some(HIT),
        [0.0, 0.03, 0.07],
    );
    p.root.yaw = -38.0 * DEG * heading.sin() * ramp(t, 0.04, 0.24) * ramp(t, HIT, 0.28);
    p
}

fn swat(action: CatAction, t: f32, heading: f32, (dx, dz): (f32, f32)) -> Pose {
    let both = action == CatAction::PawBoth;
    let side = usize::from(action == CatAction::PawRight);
    let mut p = if both {
        both_paws(t, heading)
    } else {
        single_paw(t, side, heading)
    };
    let (sin, cos) = p.root.yaw.sin_cos();
    for (i, leg) in p.legs.iter_mut().enumerate() {
        if i == side || (both && i < 2) {
            leg.x += dx;
            leg.z += dz;
        } else {
            // 身体前转时，支撑脚反向补偿，保持落地点。
            (leg.x, leg.z) = (leg.x * cos - leg.z * sin, leg.z * cos + leg.x * sin);
        }
    }
    p.chest.x += dx * 0.25;
    p.chest.z += dz * 0.25;
    if t >= HIT {
        p.fx.phase = ((t - HIT) / 0.36).min(1.0);
        let flash = (1.0 - p.fx.phase).powf(1.4);
        if both || side == 0 {
            p.fx.impact_l = flash;
        }
        if both || side == 1 {
            p.fx.impact_r = flash;
        }
    }
    p
}

/// 旋转时脚掌交替支撑，落地的爪子反向旋转，抬起后才换落点。
fn pivot_steps(p: &mut Pose, turns: f32, step: f32, duty: f32, amount: f32) {
    for (leg, offset) in p.legs.iter_mut().zip([0.0, 0.5, 0.54, 0.04]) {
        let u = (turns / step - offset).rem_euclid(1.0);
        let swing = ((u - duty) / (1.0 - duty)).max(0.0);
        let shift = duty * (0.5 + ramp(swing, 0.0, 1.0)) - u.min(duty);
        let (s, c) = (shift * step * TAU * amount).sin_cos();
        (leg.x, leg.z) = (leg.x * c + leg.z * s, leg.z * c - leg.x * s);
        let height = sin(swing * 0.5);
        leg.y += 12.0 * amount * height;
        leg.curl = leg.curl.max(0.9 * amount * height.powi(2));
    }
}

fn purr(t: f32) -> Pose {
    let rest = idle(0.0);
    let mut dip = rest;
    dip.chest.y = 27.0;
    dip.pelvis.y = 26.0;
    dip.head.y = 49.0;
    dip.head.pitch = DEG * 6.0;
    dip.tail.lift = DEG * 60.0;
    let mut tall = rest;
    tall.chest.y = 32.0;
    tall.pelvis.y = 29.5;
    tall.head = head(0.0, 57.0, 22.0, 0.0, -7.0, 0.0);
    tall.tail.lift = DEG * 90.0;
    tall.tail.curl_up = DEG * 6.0;
    let mut settle = rest;
    settle.chest.y -= 1.0;
    settle.head.y = 51.0;
    let mut p = sequence(
        t,
        &[
            (0.0, rest),
            (0.07, dip),
            (0.17, tall),
            (0.84, tall),
            (0.93, settle),
            (1.0, rest),
        ],
        None,
        [0.0, 0.02, 0.03],
    );

    // 中段匀速旋转，首尾线性加减速，一圈走六步。
    let progress = ((t - 0.09) / 0.8).clamp(0.0, 1.0);
    let edge = progress.min(1.0 - progress);
    let distance = if edge < 0.16 {
        edge.powi(2) / 0.32
    } else {
        edge - 0.08
    } / 0.84;
    let turns = if progress < 0.5 {
        distance
    } else {
        1.0 - distance
    };
    p.root.yaw = turns * TAU;
    pivot_steps(&mut p, turns, 1.0 / 6.0, 0.56, window(t, 0.08, 0.92, 0.07));
    let beat = turns * 6.0;
    let weight = window(t, 0.07, 0.95, 0.1);
    p.chest.y += 1.9 * weight * swell(2.0 * beat - 0.05);
    p.pelvis.y += 1.6 * weight * swell(2.0 * beat - 0.12);
    p.head.y += 2.0 * weight * swell(2.0 * beat - 0.16);
    p.head.roll += DEG * 7.0 * weight * sin(beat - 0.1);
    p.head.yaw += DEG * 14.0 * weight;
    p.chest.roll = DEG * 4.0 * weight * sin(beat);
    p.pelvis.roll = -p.chest.roll;
    p.tail.wave = 0.1 * weight;
    p.tail.phase = -9.0 * TAU * t;
    p.tail.curl_side += DEG * weight * (9.0 * sin(17.0 * t) - 10.0 * window(t, 0.1, 0.9, 0.15));
    p.eyes.happy = window(t, 0.09, 0.95, 0.05);
    p.fx.purr = weight;
    p.fx.hearts = window(t, 0.16, 0.97, 0.1);
    p.fx.phase = (t * 2.0).fract();
    p
}

/// 将急起慢停的角速度 min(u / a, 1) * (1 - u)^0.75 积分并归一化，
/// 不依赖逐帧累加，跳帧后也会恰好转满三圈。
fn spin_turns(u: f32) -> f32 {
    const A: f32 = 0.14;
    let total = (1.0 - (1.0 - A).powf(2.75)) / (A * 2.75);
    let left = 1.0 - u;
    let angle = if u < A {
        ((1.0 - left.powf(2.75)) / 2.75 - u * left.powf(1.75)) / A
    } else {
        total - left.powf(1.75)
    };
    3.0 * (angle / total).clamp(0.0, 1.0)
}

fn tumble(t: f32) -> Pose {
    let rest = idle(0.0);
    let mut wind = rest;
    wind.root.yaw = -26.0 * DEG;
    wind.pelvis.y = 21.0;
    wind.chest.y = 22.0;
    wind.head = head(0.0, 42.0, 23.0, -14.0, 0.0, 0.0);
    wind.tail.side = 20.0 * DEG;
    wind.tail.curl_side = 40.0 * DEG;
    wind.ears = [ear(8.0, 0.0); 2];
    let wide = stance(paw(14.0, 0.0, 19.0, 0.0), paw(14.0, 0.0, -19.0, 0.0));
    let spin = Pose {
        chest: body(0.0, 26.0, 14.0, 0.0),
        pelvis: body(0.0, 24.0, -16.5, 0.0),
        head: head(0.0, 48.0, 23.0, 0.0, -2.0, 0.0),
        ears: [ear(8.0, 14.0); 2],
        tail: tail(30.0, 10.0, -25.0, -95.0),
        legs: wide,
        ..rest
    };
    let mut stagger = Pose {
        chest: body(6.0, 24.0, 14.0, 0.0),
        pelvis: body(3.0, 22.0, -16.5, 0.0),
        head: head(12.0, 44.0, 23.0, 0.0, 4.0, -18.0),
        legs: wide,
        ..rest
    };
    stagger.root.roll = -10.0 * DEG;
    stagger.tail.lift = 45.0 * DEG;
    stagger.tail.side = 25.0 * DEG;
    stagger.tail.curl_side = 60.0 * DEG;
    stagger.legs[1] = paw(-14.0, 9.0, 21.0, 0.3);
    stagger.legs[3].y = 4.0;
    let mut tip = Pose {
        chest: body(-6.0, 25.0, 14.0, 0.0),
        pelvis: body(-4.0, 22.0, -16.5, 0.0),
        head: head(-14.0, 45.0, 23.0, 0.0, -6.0, 20.0),
        legs: wide,
        ..rest
    };
    tip.root.roll = 13.0 * DEG;
    tip.root.yaw = -10.0 * DEG;
    tip.tail.lift = 60.0 * DEG;
    tip.tail.side = -20.0 * DEG;
    tip.tail.curl_side = -50.0 * DEG;
    tip.legs[0] = paw(18.0, 17.0, 22.0, 0.2);
    tip.legs[2] = paw(17.0, 9.0, -19.0, 0.0);
    let mut land = Pose {
        pelvis: body(0.0, 25.0, -16.5, 0.0),
        chest: body(0.0, 25.0, 11.0, 0.0),
        head: head(-2.0, 38.0, 27.0, 8.0, 40.0, 0.0),
        legs: [
            paw(12.0, -6.0, 18.0, 0.0),
            paw(-6.0, -8.0, 23.0, 0.0),
            paw(12.0, -6.0, -18.0, 0.0),
            paw(-6.0, -8.0, -23.0, 0.0),
        ],
        tail: tail(25.0, 25.0, -10.0, 0.0),
        ..rest
    };
    land.root = Root {
        x: 24.0,
        y: 7.0,
        z: 6.0,
        roll: 90.0 * DEG,
        yaw: -30.0 * DEG,
        ..Default::default()
    };
    let supine = Pose {
        root: Root {
            x: 12.0,
            y: 9.0,
            z: 9.0,
            roll: 150.0 * DEG,
            yaw: -35.0 * DEG,
            ..Default::default()
        },
        head: head(-2.0, 34.0, 27.0, -25.0, 62.0, 0.0),
        legs: [
            paw(24.0, -13.0, 13.0, 0.0),
            paw(-24.0, -9.0, 12.0, 0.0),
            paw(26.0, -8.0, -22.0, 0.0),
            paw(-18.0, -13.0, -22.0, 0.0),
        ],
        tail: tail(25.0, -20.0, 0.0, -55.0),
        ..land
    };
    let mut bounce = supine;
    bounce.root.roll = 162.0 * DEG;
    bounce.root.y = 13.0;
    bounce.head.pitch = 50.0 * DEG;
    bounce.legs = [
        paw(28.0, -14.0, 18.0, 0.0),
        paw(-23.0, -10.0, 12.0, 0.0),
        paw(30.0, -8.0, -28.0, 0.0),
        paw(-21.0, -14.0, -22.0, 0.0),
    ];
    bounce.tail.curl_up = 20.0 * DEG;
    let rise = Pose {
        root: Root {
            x: 8.0,
            y: 3.0,
            roll: 34.0 * DEG,
            yaw: -14.0 * DEG,
            ..Default::default()
        },
        pelvis: body(0.0, 17.0, -16.5, 0.0),
        chest: body(0.0, 18.0, 14.0, 0.0),
        head: head(5.0, 37.0, 21.0, 0.0, 14.0, -16.0),
        legs: [
            paw(15.0, 0.0, 20.0, 0.0),
            paw(-6.0, 0.0, 17.0, 0.0),
            paw(14.0, 0.0, -17.0, 0.0),
            paw(-7.0, 0.0, -17.0, 0.0),
        ],
        ..rest
    };
    let mut settle = rest;
    settle.chest.y = 25.0;
    settle.pelvis.y = 23.5;
    settle.head.y = 46.0;
    settle.head.pitch = 5.0 * DEG;
    settle.legs = wide;
    let mut p = sequence(
        t,
        &[
            (0.0, rest),
            (0.05, wind),
            (0.13, spin),
            (0.34, spin),
            (0.43, stagger),
            (0.51, tip),
            (0.57, land),
            (0.61, bounce),
            (0.65, supine),
            (0.82, supine),
            (0.885, rise),
            (0.925, settle),
            (1.0, rest),
        ],
        Some(0.57),
        [0.0, 0.012, 0.02],
    );

    // 侧翻的平移先转回局部骨架，令翻倒方向随身体朝向旋转。
    let (sr, cr) = p.root.roll.sin_cos();
    let offset = (p.root.x * cr, -p.root.x * sr, p.root.z);
    let move_joint = |x: &mut f32, y: &mut f32, z: &mut f32| {
        *x += offset.0;
        *y += offset.1;
        *z += offset.2;
    };
    for b in [&mut p.chest, &mut p.pelvis] {
        move_joint(&mut b.x, &mut b.y, &mut b.z);
    }
    move_joint(&mut p.head.x, &mut p.head.y, &mut p.head.z);
    for leg in &mut p.legs {
        move_joint(&mut leg.x, &mut leg.y, &mut leg.z);
    }
    let u = ((t - 0.05) / 0.35).clamp(0.0, 1.0);
    let turns = spin_turns(u);
    let active = window(t, 0.07, 0.43, 0.05);
    p.root.yaw += turns * TAU;
    p.root.x = 3.5 * active * sin(turns);
    p.root.z = 3.5 * active * cos(turns);
    pivot_steps(&mut p, turns, 0.42, 0.5, active);
    p.root.roll += DEG * 6.0 * active * sin(u * 3.0);
    p.head.roll += DEG * 9.0 * active * sin(u * 3.0 - 0.12);

    let kick = window(t, 0.64, 0.85, 0.05);
    let beats = (t - 0.64) / 0.115;
    p.legs[0].z += 3.5 * kick * sin(beats);
    p.legs[1].z += 2.0 * kick * sin(beats - 0.5);
    p.legs[2].z += 3.0 * kick * sin(beats - 0.3);
    p.legs[3].y += 2.0 * kick * sin(beats - 0.2);
    p.head.roll += 7.0 * DEG * kick * sin(beats * 0.5);
    p.tail.curl_up += 40.0 * DEG * pulse(t, 0.745, 0.05);
    p.eyes.dizzy = ramp(t, 0.12, 0.20) * ramp(t, 0.90, 0.885);
    p.eyes.phase = if t < 0.92 { 3.0 * TAU * t } else { 0.0 };
    p.fx.stars = ramp(t, 0.52, 0.6) * ramp(t, 0.9, 0.85);
    p.fx.phase = (t * 3.0).fract();
    shake_head(&mut p, t, 0.885, 0.985, 3.0);
    p
}

fn roll(angle: f32) -> Pose {
    let bump = (0.5 + 0.5 * (angle - 130.0 * DEG).cos()).powf(1.5);
    let mut p = Pose {
        root: Root {
            pivot_y: 22.0,
            y: 2.0 * bump,
            pitch: angle,
            ..Default::default()
        },
        pelvis: body(0.0, 18.0, -10.0, 0.0),
        chest: body(0.0, 26.0, 0.0, 0.0),
        head: head(0.0, 21.0, 14.0, 0.0, 32.0, 0.0),
        ears: [ear(10.0 + 85.0 * bump, 0.0); 2],
        legs: stance(paw(7.0, 3.0, 6.0, 1.0), paw(9.0, 2.0, -2.0, 1.0)),
        tail: tail(-115.0, -120.0, 0.0, 0.0),
        ..Default::default()
    };
    p.tail.ground = 0.0;
    p.shadow.scale -= 0.06 * bump;
    p
}

fn background_gait(s: &RenderState) -> Option<Pose> {
    matches!(s.gait, CatAction::Walk | CatAction::Run)
        .then(|| gait(s.gait_phase / TAU, s.gait == CatAction::Run, s.stride_scale))
}

fn stretch(s: &RenderState, t: f32) -> Pose {
    let (dx, dz) = s.paw_offset;
    let pull = swell(t);
    let breath = swell(t * 2.0);
    let mut p = Pose {
        pelvis: body(0.0, 32.0, -20.0 - 1.5 * pull, 0.0),
        chest: body(0.25 * dx, 15.5 + 0.6 * breath, 11.0 - pull + 0.25 * dz, 0.0),
        head: head(
            0.0,
            32.0 + 0.8 * breath,
            21.0 - pull,
            0.0,
            4.0,
            3.0 * sin(t),
        ),
        ears: [ear(14.0, 8.0); 2],
        tail: tail(74.0, 34.0, 12.0 * sin(t), 34.0 * sin(t - 0.14)),
        legs: stance(paw(6.5, 0.0, 40.0 + dz, 0.0), paw(10.0, 0.0, -22.0, 0.0)),
        ..Default::default()
    };
    p.legs[0].x += dx;
    p.legs[1].x += dx;
    p.eyes.open = 1.0 - pulse(t, 0.5, 0.05);
    if let Some(base) = background_gait(s) {
        // 前爪抓住目标，后爪依旧交替迈步。
        p.pelvis = base.pelvis.lerp(p.pelvis, 0.85);
        p.chest = base.chest.lerp(p.chest, 0.9);
        p.head = base.head.lerp(p.head, 0.9);
        p.tail = base.tail.lerp(p.tail, 0.9);
        for i in 2..4 {
            p.legs[i] = base.legs[i];
            p.legs[i].z -= 5.0;
        }
    }
    p
}

fn meow(mut p: Pose, t: f32) -> Pose {
    let seconds = t * CatAction::Meow.duration();
    let breath = ramp(t, 0.03, 0.17) * ramp(t, 0.95, 0.72) - 0.16 * pulse(t, 0.03, 0.05);
    let voice = breath.max(0.0);
    p.pelvis.y -= 1.5 * breath;
    p.chest.y += 3.0 * breath;
    p.chest.z += 1.5 * breath;
    p.head.y += 6.0 * breath;
    p.head.z += 3.0 * breath;
    p.head.pitch -= 19.0 * DEG * breath;
    p.head.x += 0.5 * voice * (seconds * 67.0).sin();
    p.head.roll += 1.6 * DEG * voice * (seconds * 53.0).sin();
    for ear in &mut p.ears {
        ear.pitch += DEG * 20.0 * breath;
        ear.splay += DEG * 16.0 * breath;
    }
    p.tail.lift += 16.0 * DEG * breath;
    p.tail.curl_up -= 22.0 * DEG * breath;
    p.eyes.happy = ramp(voice, 0.3, 0.7);
    p.mouth = voice * (1.0 + 0.07 * (seconds * 41.0).sin());
    p.fx.meow = voice;
    p.fx.boil = (seconds * 7.0).floor() % 3.0;
    p
}

// 移动中拍爪时保留支撑脚步态，前爪只在挥拍窗口脱离原有轨迹。
fn moving_swat(s: &RenderState, mut p: Pose) -> Pose {
    let Some(base) = background_gait(s) else {
        return p;
    };
    let weight = ramp(s.action_progress, 0.0, 0.1) * ramp(s.action_progress, 1.0, 0.76);
    let left = s.action != CatAction::PawRight;
    let right = s.action != CatAction::PawLeft;
    for (i, active) in [left, right, false, false].into_iter().enumerate() {
        p.legs[i] = if active {
            base.legs[i].lerp(p.legs[i], weight)
        } else {
            base.legs[i]
        };
    }
    p.root = base.root.lerp(p.root, 0.4 * weight);
    p.pelvis = base.pelvis.lerp(p.pelvis, 0.45 * weight);
    p.chest = base.chest.lerp(p.chest, 0.7 * weight);
    p.head = base.head.lerp(p.head, 0.85 * weight);
    p.tail = base.tail.lerp(p.tail, 0.85 * weight);
    p.ears = std::array::from_fn(|i| base.ears[i].lerp(p.ears[i], 0.85 * weight));
    p.shadow = base.shadow;
    p
}

pub(crate) fn sample(s: &RenderState) -> Pose {
    use CatAction::*;
    let t = s.action_progress.clamp(0.0, 1.0);
    match s.action {
        Idle => idle(t),
        Walk | Run => gait(s.gait_phase / TAU, s.action == Run, s.stride_scale),
        Sit | Loading => sit(t, s.action == Loading),
        LieDown => lie_down(t),
        Sleep => sleep(t),
        WakeUp => wake(t),
        PawLeft | PawRight | PawBoth => {
            let heading = PI * 0.5 - s.yaw;
            moving_swat(s, swat(s.action, t, heading, s.paw_offset))
        }
        Roll => roll(s.roll_angle),
        Purr360 => purr(t),
        SpinFall => tumble(t),
        Stretch => stretch(s, t),
        Meow => meow(background_gait(s).unwrap_or_else(|| idle(0.0)), t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cat_core::{CatWorld, PhysicsParams};

    #[test]
    fn gait_keeps_ground_contact_at_a_walk_and_has_two_flights_at_a_run() {
        let airborne = |t, run| gait(t, run, 1.0).legs.iter().all(|leg| leg.y > 0.01);
        for frame in 0..120 {
            assert!(!airborne(frame as f32 / 120.0, false));
        }
        assert!(airborne(0.38, true) && airborne(0.9, true));
        assert!(!airborne(0.2, true) && !airborne(0.65, true));
        let planted = |t| gait(t, false, 1.5).legs[2].z;
        assert!((planted(0.1) - planted(0.2) - 6.0).abs() < 0.001);
    }

    #[test]
    fn strike_follows_the_target_and_does_not_freeze_other_legs() {
        let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
        s.action = CatAction::PawRight;
        s.gait = CatAction::Walk;
        s.gait_phase = 0.05 * TAU;
        s.stride_scale = 1.0;
        s.paw_offset = (2.0, 3.0);
        s.action_progress = 0.24;
        let raised = sample(&s);
        assert!(raised.legs[1].y > 45.0 && raised.fx.impact_r == 0.0);
        s.action_progress = HIT;
        let hit = sample(&s);
        assert_eq!(
            (hit.legs[1].x, hit.legs[1].y, hit.legs[1].z),
            (-3.0, 0.0, 43.0)
        );
        assert_eq!((hit.fx.impact_l, hit.fx.impact_r), (0.0, 1.0));
        assert!(hit.legs[0].y > 8.0);
        s.action = CatAction::PawBoth;
        let pair = sample(&s);
        assert_eq!((pair.fx.impact_l, pair.fx.impact_r), (1.0, 1.0));
        assert_eq!((pair.legs[0].x + pair.legs[1].x) * 0.5, 2.0);
    }

    #[test]
    fn dragging_keeps_the_front_paws_on_target_while_the_rear_paws_walk() {
        let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
        s.action = CatAction::Stretch;
        s.paw_offset = (3.0, -6.0);
        s.gait = CatAction::Walk;
        s.gait_phase = 0.8 * TAU;
        let p = sample(&s);
        assert!(p.legs[2].y > 8.0 && p.legs[3].y == 0.0);
        assert_eq!(p.legs[0].z, 34.0);
        assert_eq!((p.legs[0].x + p.legs[1].x) * 0.5, 3.0);
        s.action = CatAction::Meow;
        s.action_progress = 0.5;
        let calling = sample(&s);
        assert!(calling.mouth > 0.9);
        assert_eq!(calling.legs[2].y, p.legs[2].y);
    }

    #[test]
    fn sleeping_and_waking_share_the_folded_pose() {
        let asleep = sleep(0.0);
        for p in [lie_down(1.0), wake(0.0)] {
            assert!((p.head.y - asleep.head.y).abs() < 1e-4);
            assert_eq!(p.eyes.open, 0.0);
            assert_eq!(p.fx.zzz, 1.0);
        }
        let stretch = wake(0.6);
        assert!(stretch.pelvis.y > 30.0 && stretch.chest.y < 12.0);
        assert_eq!(stretch.legs[0].z, 40.0);
        assert_eq!(wake(1.0).eyes.open, 1.0);
    }

    #[test]
    fn tumbles_three_turns_then_lands_and_recovers() {
        assert!((tumble(0.4).root.yaw - 3.0 * TAU).abs() < 0.01);
        let fallen = tumble(0.75);
        assert!(fallen.root.roll > 2.5 && fallen.eyes.dizzy == 1.0 && fallen.fx.stars == 1.0);
        let up = tumble(1.0);
        assert_eq!((up.root.roll, up.eyes.dizzy, up.fx.stars), (0.0, 0.0, 0.0));
        assert!((purr(0.49).root.yaw - PI).abs() < 0.001);
        assert_eq!(purr(0.49).fx.hearts, 1.0);
        assert_eq!(purr(1.0).root.yaw, TAU);
    }
}
