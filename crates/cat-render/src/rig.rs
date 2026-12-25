use std::f32::consts::PI;

use cat_core::{CatAction, CatCoat, RenderState};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

/// 实时矢量渲染画布分辨率（2× 高清：224x224 像素对应 ~112x112 逻辑像素画幅）
pub const RIG_TEX_SIZE: u32 = 224;
pub const RIG_LOGICAL_SIZE: f32 = 112.0;

// 22° 俯角正交投影常量（对齐 cat-cursor-xi.vercel.app）
const ELEV_SIN: f32 = 0.374_606_6;
const ELEV_COS: f32 = 0.927_183_9;

#[derive(Debug, Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    fn len(self) -> f32 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }

    fn norm(self) -> Self {
        let l = self.len().max(1e-5);
        self.scale(1.0 / l)
    }
}

#[derive(Debug, Clone, Copy)]
struct Projected {
    x: f32,
    y: f32,
    depth: f32,
}

#[derive(Debug, Clone, Copy)]
struct Camera {
    cx: f32,
    cy: f32,
    unit: f32,
    yaw: f32,
    pitch: f32,
    roll: f32,
    body_lift: f32,
    squash_y: f32,
}

impl Camera {
    fn project(&self, p: Vec3) -> Projected {
        let mut x = p.x;
        let mut y = p.y * self.squash_y;
        let mut z = p.z;

        // 1. 局部侧倾 (roll around X)
        if self.roll.abs() > 1e-4 {
            let (sr, cr) = self.roll.sin_cos();
            let ny = y * cr - z * sr;
            let nz = y * sr + z * cr;
            y = ny;
            z = nz;
        }
        // 2. 局部俯仰 (pitch around Z)
        if self.pitch.abs() > 1e-4 {
            let (sp, cp) = self.pitch.sin_cos();
            let nx = x * cp - y * sp;
            let ny = x * sp + y * cp;
            x = nx;
            y = ny;
        }
        // 3. 世界偏航旋转 (yaw around Y)
        let (sy, cy) = self.yaw.sin_cos();
        let wx = x * cy - z * sy;
        let wz = x * sy + z * cy;
        let wy = y + self.body_lift;

        // 4. 22° 俯角正交投影到画布像素坐标
        Projected {
            x: self.cx + wx * self.unit,
            y: self.cy + (wz * ELEV_SIN - wy * ELEV_COS) * self.unit,
            depth: wz * ELEV_COS + wy * ELEV_SIN,
        }
    }

    fn project_dir(&self, d: Vec3) -> Vec3 {
        let mut x = d.x;
        let mut y = d.y;
        let mut z = d.z;
        if self.roll.abs() > 1e-4 {
            let (sr, cr) = self.roll.sin_cos();
            let ny = y * cr - z * sr;
            let nz = y * sr + z * cr;
            y = ny;
            z = nz;
        }
        if self.pitch.abs() > 1e-4 {
            let (sp, cp) = self.pitch.sin_cos();
            let nx = x * cp - y * sp;
            let ny = x * sp + y * cp;
            x = nx;
            y = ny;
        }
        let (sy, cy) = self.yaw.sin_cos();
        let wx = x * cy - z * sy;
        let wz = x * sy + z * cy;
        // 返回相机空间的 (right, up, toward_camera)
        Vec3::new(wx, y * ELEV_COS - wz * ELEV_SIN, wz * ELEV_COS + y * ELEV_SIN)
    }
}

#[derive(Debug, Clone, Copy)]
enum CoatPattern {
    Solid,
    Tabby(Color),
    Tuxedo,
    Calico(Color, Color),
    Siamese(Color),
    Heterochromia(Color),
}

#[derive(Debug, Clone, Copy)]
struct CoatPalette {
    fur: Color,
    rim: Color,
    belly: Color,
    ear_in: Color,
    eye: Color,
    pupil: Option<Color>,
    nose: Color,
    mouth: Color,
    pattern: CoatPattern,
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

fn palette_for(coat: CatCoat) -> CoatPalette {
    match coat {
        CatCoat::Black => CoatPalette {
            fur: rgba(12, 13, 16, 255),
            rim: rgba(65, 67, 74, 255),
            belly: rgba(24, 26, 32, 255),
            ear_in: rgba(62, 44, 52, 255),
            eye: rgba(234, 183, 60, 255),
            pupil: None, // 原版标志性金色空心眼环
            nose: rgba(74, 56, 62, 255),
            mouth: rgba(163, 42, 56, 255),
            pattern: CoatPattern::Solid,
        },
        CatCoat::Orange => CoatPalette {
            fur: rgba(238, 142, 53, 255),
            rim: rgba(180, 82, 15, 255),
            belly: rgba(255, 243, 220, 255),
            ear_in: rgba(244, 165, 156, 255),
            eye: rgba(255, 244, 218, 255),
            pupil: Some(rgba(29, 13, 4, 255)),
            nose: rgba(214, 102, 86, 255),
            mouth: rgba(107, 20, 32, 255),
            pattern: CoatPattern::Tabby(rgba(197, 95, 20, 255)),
        },
        CatCoat::Tuxedo => CoatPalette {
            fur: rgba(24, 27, 34, 255),
            rim: rgba(72, 78, 92, 255),
            belly: rgba(250, 249, 245, 255),
            ear_in: rgba(234, 156, 174, 255),
            eye: rgba(154, 226, 98, 255),
            pupil: Some(rgba(18, 24, 16, 255)),
            nose: rgba(236, 142, 160, 255),
            mouth: rgba(163, 42, 56, 255),
            pattern: CoatPattern::Tuxedo,
        },
        CatCoat::Calico => CoatPalette {
            fur: rgba(252, 247, 238, 255),
            rim: rgba(214, 202, 184, 255),
            belly: rgba(255, 255, 255, 255),
            ear_in: rgba(244, 165, 178, 255),
            eye: rgba(232, 168, 48, 255),
            pupil: Some(rgba(30, 20, 10, 255)),
            nose: rgba(236, 140, 154, 255),
            mouth: rgba(184, 68, 88, 255),
            pattern: CoatPattern::Calico(rgba(236, 139, 50, 255), rgba(44, 38, 46, 255)),
        },
        CatCoat::Siamese => CoatPalette {
            fur: rgba(243, 231, 211, 255),
            rim: rgba(204, 186, 160, 255),
            belly: rgba(250, 243, 230, 255),
            ear_in: rgba(118, 86, 70, 255),
            eye: rgba(102, 194, 255, 255),
            pupil: Some(rgba(16, 42, 68, 255)),
            nose: rgba(62, 42, 32, 255),
            mouth: rgba(138, 53, 64, 255),
            pattern: CoatPattern::Siamese(rgba(74, 52, 40, 255)),
        },
        CatCoat::White => CoatPalette {
            fur: rgba(250, 249, 246, 255),
            rim: rgba(206, 202, 194, 255),
            belly: rgba(255, 255, 255, 255),
            ear_in: rgba(247, 168, 184, 255),
            eye: rgba(98, 184, 255, 255),
            pupil: Some(rgba(24, 26, 32, 255)),
            nose: rgba(245, 154, 176, 255),
            mouth: rgba(196, 80, 104, 255),
            pattern: CoatPattern::Heterochromia(rgba(240, 182, 58, 255)),
        },
    }
}

/// 实时 3D 骨骼矢量贴纸猫渲染器（复用双 Pixmap 零分配）
pub struct ProceduralCatRig {
    cat_buf: Pixmap,
    out_buf: Pixmap,
    outline_offsets: Vec<(i32, i32)>,
}

impl ProceduralCatRig {
    pub fn new() -> Self {
        let mut outline_offsets = Vec::new();
        // 半径 4.2px 的圆形轮廓核（在 224x224 2× 画幅下约等于 2.1px 均匀贴纸白边）
        let r = 4i32;
        for dy in -r..=r {
            for dx in -r..=r {
                let d2 = dx * dx + dy * dy;
                if d2 <= 18 {
                    outline_offsets.push((dx, dy));
                }
            }
        }
        Self {
            cat_buf: Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE).expect("cat pixmap"),
            out_buf: Pixmap::new(RIG_TEX_SIZE, RIG_TEX_SIZE).expect("out pixmap"),
            outline_offsets,
        }
    }

    /// 按当前 RenderState 实时渲染一帧带贴纸白边、地面软影与粒子特效的 RGBA8 纹理
    pub fn render_frame(&mut self, state: &RenderState) -> &[u8] {
        self.cat_buf.fill(Color::TRANSPARENT);
        self.out_buf.fill(Color::TRANSPARENT);

        let pal = palette_for(state.coat);
        let t = state.total_time;
        let at = state.anim_time;
        let prog = state.action_progress;

        // 计算当前动作驱动的姿态与相机变换
        let mut yaw = state.yaw;
        let mut pitch = state.body_pitch;
        let mut roll = state.bank_roll;
        let body_lift: f32;
        let mut squash_y = 1.0f32;
        let mut breath = (t * 2.8).sin() * 0.5;

        match state.action {
            CatAction::Idle => {
                body_lift = breath * 0.6;
            }
            CatAction::Sit => {
                pitch -= 0.24;
                body_lift = -2.0 + breath * 0.4;
            }
            CatAction::LieDown => {
                let k = smoothstep(prog);
                body_lift = -9.0 * k;
                squash_y = 1.0 - 0.16 * k;
            }
            CatAction::Sleep => {
                body_lift = -9.5;
                squash_y = 0.84 + (t * 1.9).sin() * 0.03;
                breath = (t * 1.9).sin() * 1.1;
            }
            CatAction::WakeUp => {
                let k = (prog * PI).sin();
                body_lift = -6.0 * (1.0 - prog) + 2.5 * k;
                pitch -= 0.18 * k;
                squash_y = 0.88 + 0.18 * k;
            }
            CatAction::Walk => {
                let bob = (state.gait_phase * 2.0).sin().abs();
                body_lift = bob * 2.2;
                pitch += (state.gait_phase * 2.0).cos() * 0.05;
            }
            CatAction::Run => {
                let gallop = state.gait_phase;
                body_lift = (gallop.sin().max(0.0)) * 6.5;
                pitch += gallop.cos() * 0.18;
                squash_y = 0.94 + gallop.sin().abs() * 0.08;
            }
            CatAction::PawLeft | CatAction::PawRight => {
                let strike = (prog * PI).sin();
                pitch -= 0.22 * strike;
                body_lift = 1.5 * strike;
            }
            CatAction::PawBoth => {
                let hop = (prog * PI).sin();
                body_lift = 10.0 * hop;
                pitch -= 0.28 * hop;
                squash_y = 1.0 + 0.1 * hop;
            }
            CatAction::Roll => {
                // 滚轮团球翻滚
                body_lift = 2.0 + (state.roll_angle * 2.0).sin().abs() * 2.5;
                pitch = state.roll_angle;
            }
            CatAction::Purr360 => {
                // 轻柔摇晃：开心 360° 咕噜转圈
                yaw += smoothstep(prog) * 2.0 * PI;
                body_lift = 1.5 + (at * 10.0).sin() * 1.2;
                roll += (at * 8.0).sin() * 0.14;
            }
            CatAction::SpinFall => {
                // 剧烈甩动：腾空旋转 -> 翻肚皮晕眩 -> 爬起
                if prog < 0.35 {
                    let k = prog / 0.35;
                    yaw += k * 4.0 * PI;
                    body_lift = (k * PI).sin() * 18.0;
                    roll = k * PI;
                } else if prog < 0.82 {
                    let k = (prog - 0.35) / 0.47;
                    body_lift = -5.5;
                    roll = PI + (k * 14.0).sin() * 0.22;
                    squash_y = 0.88;
                } else {
                    let k = (prog - 0.82) / 0.18;
                    roll = PI * (1.0 - smoothstep(k));
                    body_lift = -5.5 * (1.0 - k) + (k * PI).sin() * 3.5;
                }
            }
        }

        let cam = Camera {
            cx: RIG_TEX_SIZE as f32 * 0.5,
            cy: RIG_TEX_SIZE as f32 * 0.58,
            unit: 2.35, // 2× 高清比例，使猫在 112 逻辑画幅中占比饱满优雅
            yaw,
            pitch,
            roll,
            body_lift,
            squash_y,
        };

        // 第一层（直接画到 out_buf）：地面柔和椭圆阴影
        draw_ground_shadow(&mut self.out_buf, &cam, state);

        // 第二层（画到 cat_buf）：深度排序的 3D 骨骼零件（尾巴、四肢、躯干、头部、耳朵、五官）
        if state.action == CatAction::Roll {
            draw_rolling_ball_cat(&mut self.cat_buf, &cam, &pal, state);
        } else {
            draw_articulated_cat(&mut self.cat_buf, &cam, &pal, state, breath);
        }

        // 第三层：为整个猫轮廓生成均匀丝滑的贴纸浅米白描边 (#F6F6F3)，并把猫本体叠加在上方
        composite_with_sticker_outline(&self.cat_buf, &mut self.out_buf, &self.outline_offsets);

        // 第四层（前景特效层）：Sleep 的 zZZ、Purr360 的爱心、SpinFall 的晕眩旋转星星
        draw_foreground_fx(&mut self.out_buf, &cam, state);

        // tiny-skia Pixmap 内部存储为 premultiplied RGBA8；转回 straight RGBA8 给 wgpu sRGB 纹理采样
        unpremultiply_in_place(self.out_buf.data_mut());
        self.out_buf.data()
    }
}

impl Default for ProceduralCatRig {
    fn default() -> Self {
        Self::new()
    }
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn draw_ground_shadow(pm: &mut Pixmap, cam: &Camera, state: &RenderState) {
    let lift_scale = (1.0 - (cam.body_lift.max(0.0) / 42.0)).clamp(0.55, 1.0);
    let rx = if state.action == CatAction::Sleep { 24.0 } else { 21.0 } * cam.unit * lift_scale;
    let ry = 10.0 * cam.unit * lift_scale;
    let cy = cam.cy + 14.0 * cam.unit;
    // 双层柔焦阴影
    draw_ellipse(pm, cam.cx, cy, rx * 1.12, ry * 1.15, rgba(0, 0, 0, 22));
    draw_ellipse(pm, cam.cx, cy, rx * 0.84, ry * 0.84, rgba(0, 0, 0, 36));
}

#[derive(Clone, Copy)]
enum DrawItemKind {
    Limb {
        shoulder: Vec3,
        knee: Vec3,
        paw: Vec3,
        is_front: bool,
        is_left: bool,
    },
    TailSeg {
        a: Vec3,
        b: Vec3,
        ra: f32,
        rb: f32,
        seg_idx: usize,
    },
    Torso {
        pelvis: Vec3,
        mid: Vec3,
        chest: Vec3,
    },
    Head {
        center: Vec3,
    },
    Ear {
        is_left: bool,
        base: Vec3,
        tip: Vec3,
        side: Vec3,
    },
}

struct DrawItem {
    depth: f32,
    kind: DrawItemKind,
}

fn draw_articulated_cat(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    state: &RenderState,
    breath: f32,
) {
    let t = state.total_time;
    let prog = state.action_progress;
    let phase = state.gait_phase;

    // 躯干脊柱 3 节点
    let (pelvis, mid, chest, head_center) = match state.action {
        CatAction::Sit => (
            Vec3::new(-9.0, 5.5, 0.0),
            Vec3::new(-2.0, 11.5, 0.0),
            Vec3::new(5.5, 16.0 + breath * 0.4, 0.0),
            Vec3::new(10.5, 25.5 + breath * 0.5, 0.0),
        ),
        CatAction::Sleep | CatAction::LieDown => {
            let curl = if state.action == CatAction::Sleep { 1.0 } else { smoothstep(prog) };
            (
                Vec3::new(-10.0, 7.0, 3.0 * curl),
                Vec3::new(0.0, 8.0 + breath * 0.6, -2.5 * curl),
                Vec3::new(9.0, 7.5 + breath * 0.4, 1.5 * curl),
                Vec3::new(11.5 - 3.0 * curl, 11.5 + breath * 0.4, 6.5 * curl),
            )
        }
        CatAction::Run => {
            let stretch = phase.cos() * 3.2;
            (
                Vec3::new(-13.5 - stretch, 12.5, 0.0),
                Vec3::new(0.0, 14.0, 0.0),
                Vec3::new(12.5 + stretch, 14.5, 0.0),
                Vec3::new(20.5 + stretch, 21.5, 0.0),
            )
        }
        _ => (
            Vec3::new(-11.0, 11.5, 0.0),
            Vec3::new(0.0, 13.0 + breath * 0.35, 0.0),
            Vec3::new(10.0, 13.8 + breath * 0.4, 0.0),
            Vec3::new(16.5, 23.0 + breath * 0.5, 0.0),
        ),
    };

    let mut items: Vec<DrawItem> = Vec::with_capacity(24);

    // 1. 躯干
    let mid_p = cam.project(mid);
    items.push(DrawItem {
        depth: mid_p.depth,
        kind: DrawItemKind::Torso { pelvis, mid, chest },
    });

    // 2. 四条 2-bone 关节腿（FL, FR, RL, RR）
    let leg_specs = [
        (true, true, Vec3::new(chest.x + 1.5, chest.y - 3.5, -5.8)),
        (true, false, Vec3::new(chest.x + 1.5, chest.y - 3.5, 5.8)),
        (false, true, Vec3::new(pelvis.x - 0.5, pelvis.y - 2.5, -6.2)),
        (false, false, Vec3::new(pelvis.x - 0.5, pelvis.y - 2.5, 6.2)),
    ];

    for (is_front, is_left, hip) in leg_specs {
        let mut paw = Vec3::new(hip.x + if is_front { 1.5 } else { -1.5 }, 1.2, hip.z);
        match state.action {
            CatAction::Walk => {
                // 对角四拍小碎步
                let offset = match (is_front, is_left) {
                    (true, true) => 0.0,
                    (false, false) => 0.35,
                    (true, false) => PI,
                    (false, true) => PI + 0.35,
                };
                let p = phase + offset;
                paw.x += p.cos() * 7.0;
                paw.y += p.sin().max(0.0) * 5.2;
            }
            CatAction::Run => {
                // 奔跑腾跃步态（前双足与后双足反相发力）
                let offset = match (is_front, is_left) {
                    (true, true) => 0.0,
                    (true, false) => 0.45,
                    (false, true) => PI,
                    (false, false) => PI + 0.45,
                };
                let p = phase + offset;
                paw.x += p.cos() * 11.5;
                paw.y += p.sin().max(0.0) * 8.0;
            }
            CatAction::Sit => {
                if is_front {
                    paw = Vec3::new(chest.x + 4.5, 1.5, hip.z * 0.72);
                } else {
                    paw = Vec3::new(pelvis.x + 4.0, 1.8, hip.z * 1.05);
                }
            }
            CatAction::Sleep | CatAction::LieDown => {
                paw = Vec3::new(hip.x + if is_front { 4.5 } else { 2.0 }, 2.5, hip.z * 0.65);
            }
            CatAction::PawLeft if is_front && is_left => {
                let swat = (prog * PI).sin();
                paw = Vec3::new(
                    hip.x + 14.5 * swat,
                    2.0 + 13.0 * swat,
                    hip.z - 2.5 * swat,
                );
            }
            CatAction::PawRight if is_front && !is_left => {
                let swat = (prog * PI).sin();
                paw = Vec3::new(
                    hip.x + 14.5 * swat,
                    2.0 + 13.0 * swat,
                    hip.z + 2.5 * swat,
                );
            }
            CatAction::PawBoth if is_front => {
                let swat = (prog * PI).sin();
                paw = Vec3::new(hip.x + 12.5 * swat, 3.0 + 14.0 * swat, hip.z * 1.15);
            }
            CatAction::SpinFall if (0.35..0.82).contains(&prog) => {
                // 翻肚皮时四爪朝天扑腾
                let kick = (t * 22.0 + if is_left { 0.0 } else { PI }).sin() * 4.5;
                paw = Vec3::new(hip.x + kick, hip.y - 8.5, hip.z * 1.1);
            }
            _ => {}
        }

        // 2 骨解析 IK 弯曲膝盖/肘部
        let mid_pt = Vec3::new(
            (hip.x + paw.x) * 0.5 + if is_front { -2.2 } else { 2.8 },
            (hip.y + paw.y) * 0.5 + 1.8,
            (hip.z + paw.z) * 0.5,
        );
        let d = (cam.project(hip).depth + cam.project(paw).depth) * 0.5
            + if is_front { 0.8 } else { -0.4 };
        items.push(DrawItem {
            depth: d,
            kind: DrawItemKind::Limb {
                shoulder: hip,
                knee: mid_pt,
                paw,
                is_front,
                is_left,
            },
        });
    }

    // 3. 12 节渐变弯曲流动尾巴（叠加二次弹簧惯性横摆 + 正弦波浪）
    let tail_n = 12usize;
    let tail_base = Vec3::new(pelvis.x - 5.5, pelvis.y + 3.0, pelvis.z);
    let mut tail_pts = Vec::with_capacity(tail_n + 1);
    tail_pts.push(tail_base);
    let mut cur = tail_base;
    let seg_len = 3.2;

    for i in 1..=tail_n {
        let u = i as f32 / tail_n as f32;
        let (dx, dy, dz) = match state.action {
            CatAction::Sleep => {
                // 尾巴安稳绕在身侧
                let ang = u * 2.1;
                (-ang.cos() * 0.8, -0.18 * (1.0 - u), ang.sin() * 1.2)
            }
            CatAction::Run => {
                // 冲刺时向后平展流线型摆动
                let wave = (t * 14.0 - u * 4.2).sin() * 0.35;
                (-1.0, 0.25 - 0.1 * u, wave + state.tail_sway * 0.45 * u)
            }
            CatAction::Purr360 => {
                // 咕噜转圈时高高翘起摇摆
                let wave = (t * 10.0 - u * 3.5).sin() * 0.65;
                (-0.35 + u * 0.45, 0.95 - u * 0.3, wave)
            }
            _ => {
                // 平时优雅 S 形高翘微晃
                let wave = (t * 3.4 - u * 3.2).sin() * (0.28 + 0.35 * u);
                let curl_x = -0.72 + u * u * 0.85;
                let curl_y = 0.72 - u * 0.32;
                (curl_x, curl_y, wave + state.tail_sway * 0.65 * u)
            }
        };
        let step = Vec3::new(dx, dy, dz).norm().scale(seg_len);
        cur = cur.add(step);
        if cur.y < 1.8 {
            cur.y = 1.8;
        }
        tail_pts.push(cur);
    }

    for i in 0..tail_n {
        let a = tail_pts[i];
        let b = tail_pts[i + 1];
        let u0 = i as f32 / tail_n as f32;
        let u1 = (i + 1) as f32 / tail_n as f32;
        let ra = 3.8 * (1.0 - u0) + 1.5 * u0;
        let rb = 3.8 * (1.0 - u1) + 1.5 * u1;
        let depth = (cam.project(a).depth + cam.project(b).depth) * 0.5;
        items.push(DrawItem {
            depth,
            kind: DrawItemKind::TailSeg {
                a,
                b,
                ra,
                rb,
                seg_idx: i,
            },
        });
    }

    // 4. 头部 + 两只可独立摆动的弧形三角猫耳
    let head_p = cam.project(head_center);
    items.push(DrawItem {
        depth: head_p.depth + 0.5,
        kind: DrawItemKind::Head {
            center: head_center,
        },
    });

    let ear_back = match state.action {
        CatAction::Run | CatAction::SpinFall => -4.8,
        CatAction::Sleep => -2.5,
        _ => -1.0,
    };
    let ear_drop = match state.action {
        CatAction::Run | CatAction::SpinFall => -3.2,
        CatAction::Sleep => -2.2,
        _ => 0.0,
    };
    for &is_left in &[true, false] {
        let sgn = if is_left { -1.0 } else { 1.0 };
        let base = head_center.add(Vec3::new(-0.5, 6.5, sgn * 6.5));
        let tip = head_center.add(Vec3::new(
            ear_back + state.bank_roll * 3.0 * sgn,
            16.8 + ear_drop,
            sgn * 10.8,
        ));
        let side = head_center.add(Vec3::new(3.5, 4.5, sgn * 8.5));
        let d = (cam.project(base).depth + cam.project(tip).depth) * 0.5 - 0.6;
        items.push(DrawItem {
            depth: d,
            kind: DrawItemKind::Ear {
                is_left,
                base,
                tip,
                side,
            },
        });
    }

    // 严格按 3D 深度从远到近绘制
    items.sort_by(|a, b| a.depth.total_cmp(&b.depth));

    for item in items {
        match item.kind {
            DrawItemKind::Limb {
                shoulder,
                knee,
                paw,
                is_front,
                is_left,
            } => draw_limb(pm, cam, pal, shoulder, knee, paw, is_front, is_left),
            DrawItemKind::TailSeg {
                a,
                b,
                ra,
                rb,
                seg_idx,
            } => draw_tail_segment(pm, cam, pal, a, b, ra, rb, seg_idx),
            DrawItemKind::Torso { pelvis, mid, chest } => {
                draw_torso(pm, cam, pal, pelvis, mid, chest)
            }
            DrawItemKind::Ear {
                is_left,
                base,
                tip,
                side,
            } => draw_ear(pm, cam, pal, is_left, base, tip, side),
            DrawItemKind::Head { center } => draw_head_and_face(pm, cam, pal, state, center),
        }
    }
}

fn draw_limb(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    shoulder: Vec3,
    knee: Vec3,
    paw: Vec3,
    is_front: bool,
    is_left: bool,
) {
    let p0 = cam.project(shoulder);
    let p1 = cam.project(knee);
    let p2 = cam.project(paw);

    let leg_color = match pal.pattern {
        CoatPattern::Siamese(point) => point,
        CoatPattern::Calico(orange, _) if is_front && is_left => orange,
        _ => pal.fur,
    };
    let paw_color = match pal.pattern {
        CoatPattern::Tuxedo => pal.belly,
        CoatPattern::Siamese(point) => point,
        _ => leg_color,
    };

    // 大腿 + 小腿柔和圆头线条
    draw_round_stroke(pm, &[(p0.x, p0.y), (p1.x, p1.y), (p2.x, p2.y)], 7.2 * cam.unit, leg_color);
    // 边缘微弱高光/阴影轮廓让四肢有立体感
    draw_round_stroke(
        pm,
        &[(p0.x, p0.y), (p1.x, p1.y)],
        2.0 * cam.unit,
        with_alpha(pal.rim, 110),
    );
    // 萌萌圆爪子
    draw_circle(pm, p2.x, p2.y, 4.4 * cam.unit, paw_color);
}

fn draw_tail_segment(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    a: Vec3,
    b: Vec3,
    ra: f32,
    rb: f32,
    seg_idx: usize,
) {
    let pa = cam.project(a);
    let pb = cam.project(b);
    let color = match pal.pattern {
        CoatPattern::Tabby(stripe) if seg_idx % 2 == 1 => stripe,
        CoatPattern::Siamese(point) if seg_idx >= 5 => point,
        CoatPattern::Calico(orange, dark) => {
            if seg_idx >= 8 {
                dark
            } else if seg_idx >= 4 {
                orange
            } else {
                pal.fur
            }
        }
        _ => pal.fur,
    };
    let w = (ra + rb) * cam.unit;
    draw_round_stroke(pm, &[(pa.x, pa.y), (pb.x, pb.y)], w, color);
}

fn draw_torso(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    pelvis: Vec3,
    mid: Vec3,
    chest: Vec3,
) {
    let p_pelvis = cam.project(pelvis);
    let p_mid = cam.project(mid);
    let p_chest = cam.project(chest);

    // 饱满流畅的椭圆躯干胶囊
    draw_round_stroke(
        pm,
        &[(p_pelvis.x, p_pelvis.y), (p_mid.x, p_mid.y), (p_chest.x, p_chest.y)],
        21.0 * cam.unit,
        pal.fur,
    );
    draw_circle(pm, p_pelvis.x, p_pelvis.y, 11.4 * cam.unit, pal.fur);
    draw_circle(pm, p_chest.x, p_chest.y, 10.6 * cam.unit, pal.fur);

    // 顶部柔和缘光
    let rim_a = cam.project(pelvis.add(Vec3::new(0.0, 7.2, 0.0)));
    let rim_b = cam.project(mid.add(Vec3::new(0.0, 8.0, 0.0)));
    let rim_c = cam.project(chest.add(Vec3::new(0.0, 7.0, 0.0)));
    draw_round_stroke(
        pm,
        &[(rim_a.x, rim_a.y), (rim_b.x, rim_b.y), (rim_c.x, rim_c.y)],
        3.2 * cam.unit,
        with_alpha(pal.rim, 120),
    );

    // 肚皮 / 胸前白围兜 / 虎斑条纹 / 三花花斑
    match pal.pattern {
        CoatPattern::Tabby(stripe) => {
            for &t in &[0.22f32, 0.50, 0.78] {
                let c = Vec3::new(
                    pelvis.x + (chest.x - pelvis.x) * t,
                    pelvis.y + (chest.y - pelvis.y) * t + 4.5,
                    pelvis.z + (chest.z - pelvis.z) * t,
                );
                let l = cam.project(c.add(Vec3::new(0.0, -2.5, -7.2)));
                let top = cam.project(c.add(Vec3::new(0.0, 3.8, 0.0)));
                let r = cam.project(c.add(Vec3::new(0.0, -2.5, 7.2)));
                draw_round_stroke(pm, &[(l.x, l.y), (top.x, top.y), (r.x, r.y)], 3.0 * cam.unit, stripe);
            }
        }
        CoatPattern::Tuxedo => {
            let bib = cam.project(chest.add(Vec3::new(5.5, -2.5, 0.0)));
            draw_ellipse(pm, bib.x, bib.y, 7.2 * cam.unit, 8.0 * cam.unit, pal.belly);
        }
        CoatPattern::Calico(orange, dark) => {
            let patch1 = cam.project(pelvis.add(Vec3::new(2.0, 4.5, -4.0)));
            let patch2 = cam.project(mid.add(Vec3::new(1.5, 5.2, 4.5)));
            draw_ellipse(pm, patch1.x, patch1.y, 7.8 * cam.unit, 6.2 * cam.unit, orange);
            draw_ellipse(pm, patch2.x, patch2.y, 6.8 * cam.unit, 5.5 * cam.unit, dark);
        }
        CoatPattern::Siamese(_) | CoatPattern::Solid | CoatPattern::Heterochromia(_) => {
            let belly_p = cam.project(mid.add(Vec3::new(1.0, -5.8, 0.0)));
            draw_ellipse(
                pm,
                belly_p.x,
                belly_p.y,
                8.5 * cam.unit,
                5.2 * cam.unit,
                with_alpha(pal.belly, 160),
            );
        }
    }
}

fn draw_ear(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    is_left: bool,
    base: Vec3,
    tip: Vec3,
    side: Vec3,
) {
    let p_base = cam.project(base);
    let p_tip = cam.project(tip);
    let p_side = cam.project(side);

    let ear_color = match pal.pattern {
        CoatPattern::Siamese(point) => point,
        CoatPattern::Calico(orange, dark) => {
            if is_left { orange } else { dark }
        }
        _ => pal.fur,
    };

    draw_rounded_triangle(
        pm,
        (p_base.x, p_base.y),
        (p_tip.x, p_tip.y),
        (p_side.x, p_side.y),
        ear_color,
        2.8 * cam.unit,
    );

    // 耳朵朝向相机时绘制可爱粉色内耳
    let fwd = cam.project_dir(Vec3::new(1.0, 0.0, 0.0));
    if fwd.z > -0.15 {
        let ib = cam.project(base.add(tip.sub(base).scale(0.18)).add(Vec3::new(0.8, 0.0, 0.0)));
        let it = cam.project(base.add(tip.sub(base).scale(0.76)).add(Vec3::new(0.8, 0.0, 0.0)));
        let is_p = cam.project(side.add(tip.sub(side).scale(0.24)).add(Vec3::new(0.8, 0.0, 0.0)));
        draw_rounded_triangle(
            pm,
            (ib.x, ib.y),
            (it.x, it.y),
            (is_p.x, is_p.y),
            pal.ear_in,
            1.4 * cam.unit,
        );
    }
}

fn draw_head_and_face(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    state: &RenderState,
    center: Vec3,
) {
    let c = cam.project(center);
    let rx = 14.5 * cam.unit;
    let ry = 12.6 * cam.unit;

    // 饱满猫头主体
    draw_ellipse(pm, c.x, c.y, rx, ry, pal.fur);
    // 蓬松圆润双颊
    let cheek_l = cam.project(center.add(Vec3::new(2.0, -3.0, -7.5)));
    let cheek_r = cam.project(center.add(Vec3::new(2.0, -3.0, 7.5)));
    draw_circle(pm, cheek_l.x, cheek_l.y, 7.2 * cam.unit, pal.fur);
    draw_circle(pm, cheek_r.x, cheek_r.y, 7.2 * cam.unit, pal.fur);

    // 顶部柔和缘光
    let crown = cam.project(center.add(Vec3::new(-1.0, 9.5, 0.0)));
    draw_ellipse(
        pm,
        crown.x,
        crown.y,
        7.5 * cam.unit,
        3.0 * cam.unit,
        with_alpha(pal.rim, 125),
    );

    // 花纹面罩（暹罗挖煤面罩 / 橘猫额头 M 纹 / 奶牛白嘴套 / 三花额斑）
    let face_fwd = cam.project_dir(Vec3::new(1.0, 0.0, 0.0));
    match pal.pattern {
        CoatPattern::Tabby(stripe) => {
            for &dz in &[-3.2f32, 0.0, 3.2] {
                let a = cam.project(center.add(Vec3::new(5.5, 7.5, dz)));
                let b = cam.project(center.add(Vec3::new(8.5, 3.8, dz * 0.85)));
                draw_round_stroke(pm, &[(a.x, a.y), (b.x, b.y)], 2.0 * cam.unit, stripe);
            }
        }
        CoatPattern::Siamese(point) if face_fwd.z > -0.25 => {
            let mask = cam.project(center.add(Vec3::new(10.5, -1.0, 0.0)));
            draw_ellipse(pm, mask.x, mask.y, 8.8 * cam.unit, 7.0 * cam.unit, point);
        }
        CoatPattern::Tuxedo if face_fwd.z > -0.25 => {
            let muzzle = cam.project(center.add(Vec3::new(10.8, -4.0, 0.0)));
            draw_ellipse(pm, muzzle.x, muzzle.y, 7.2 * cam.unit, 4.8 * cam.unit, pal.belly);
        }
        CoatPattern::Calico(orange, dark) => {
            let p1 = cam.project(center.add(Vec3::new(2.0, 5.5, -6.5)));
            let p2 = cam.project(center.add(Vec3::new(1.0, 4.8, 6.5)));
            draw_circle(pm, p1.x, p1.y, 6.2 * cam.unit, orange);
            draw_circle(pm, p2.x, p2.y, 5.5 * cam.unit, dark);
        }
        _ => {}
    }

    // 只有在猫脸侧向/朝向镜头时绘制 3D 表面投影五官（完全背对时自然隐藏）
    if face_fwd.z < -0.22 {
        return;
    }

    let look_x = state.eye_look.0 * 1.4;
    let look_y = -state.eye_look.1 * 1.1;

    let eye_l = cam.project(center.add(Vec3::new(11.6, 1.5, -5.2)));
    let eye_r = cam.project(center.add(Vec3::new(11.6, 1.5, 5.2)));
    let nose = cam.project(center.add(Vec3::new(13.2, -2.5, 0.0)));

    let sleepy = matches!(state.action, CatAction::Sleep | CatAction::LieDown);
    let happy = state.action == CatAction::Purr360;
    let dizzy = state.action == CatAction::SpinFall;

    for (idx, ep) in [eye_l, eye_r].into_iter().enumerate() {
        let eye_col = match pal.pattern {
            CoatPattern::Heterochromia(alt) if idx == 1 => alt,
            _ => pal.eye,
        };
        let ex = ep.x + look_x * cam.unit;
        let ey = ep.y + look_y * cam.unit;

        if dizzy {
            // 晕眩螺旋眼 @ @
            draw_dizzy_spiral(pm, ex, ey, 3.8 * cam.unit, eye_col, state.total_time * 10.0);
        } else if happy {
            // 开心弯弯笑眼 ^ ^
            draw_arc_eye(pm, ex, ey, 3.8 * cam.unit, -2.8 * cam.unit, eye_col);
        } else if sleepy || state.eye_open < 0.2 {
            // 闭合睡眼 / 眨眼弧线
            draw_arc_eye(pm, ex, ey, 3.6 * cam.unit, 1.8 * cam.unit, eye_col);
        } else {
            let r = 3.6 * cam.unit;
            let ry_open = r * state.eye_open.clamp(0.25, 1.0);
            match pal.pupil {
                None => {
                    // 小黑猫经典空心金色大眼环（对标 cat-cursor-xi）
                    draw_ellipse(pm, ex, ey, r, ry_open, eye_col);
                    draw_ellipse(pm, ex, ey, r * 0.56, ry_open * 0.56, pal.fur);
                    // 一点俏皮高光
                    draw_circle(
                        pm,
                        ex - r * 0.32,
                        ey - ry_open * 0.32,
                        r * 0.22,
                        rgba(255, 250, 224, 240),
                    );
                }
                Some(pupil) => {
                    draw_ellipse(pm, ex, ey, r, ry_open, eye_col);
                    draw_ellipse(
                        pm,
                        ex + look_x * 0.5 * cam.unit,
                        ey + look_y * 0.5 * cam.unit,
                        r * 0.54,
                        ry_open * 0.72,
                        pupil,
                    );
                    draw_circle(
                        pm,
                        ex - r * 0.25,
                        ey - ry_open * 0.3,
                        r * 0.26,
                        rgba(255, 255, 255, 240),
                    );
                }
            }
        }
    }

    // 小鼻子
    draw_ellipse(pm, nose.x, nose.y, 1.9 * cam.unit, 1.3 * cam.unit, pal.nose);

    // 拍爪 / 跳起 / 晕眩时微张小嘴露粉舌
    let open_mouth = matches!(
        state.action,
        CatAction::PawLeft | CatAction::PawRight | CatAction::PawBoth | CatAction::SpinFall
    );
    if open_mouth {
        let mouth_p = cam.project(center.add(Vec3::new(13.0, -5.2, 0.0)));
        draw_ellipse(pm, mouth_p.x, mouth_p.y, 2.6 * cam.unit, 2.2 * cam.unit, pal.mouth);
        draw_ellipse(
            pm,
            mouth_p.x,
            mouth_p.y + 0.8 * cam.unit,
            1.6 * cam.unit,
            1.1 * cam.unit,
            rgba(242, 135, 140, 255),
        );
    }
}

/// 滚轮触发的团球翻滚姿态（平滑随 roll_angle 旋转）
fn draw_rolling_ball_cat(
    pm: &mut Pixmap,
    cam: &Camera,
    pal: &CoatPalette,
    state: &RenderState,
) {
    let center = cam.project(Vec3::new(0.0, 12.0, 0.0));
    let r = 17.5 * cam.unit;
    draw_circle(pm, center.x, center.y, r, pal.fur);

    // 随滚动角度旋转的条纹 / 耳尖 / 爪垫表现丝滑滚动感
    let ang = state.roll_angle;
    for k in 0..3 {
        let a = ang + k as f32 * (2.0 * PI / 3.0);
        let px = center.x + a.cos() * r * 0.56;
        let py = center.y + a.sin() * r * 0.56;
        let mark_col = match pal.pattern {
            CoatPattern::Tabby(s) => s,
            CoatPattern::Calico(o, d) => if k % 2 == 0 { o } else { d },
            CoatPattern::Siamese(p) => p,
            CoatPattern::Tuxedo => pal.belly,
            _ => pal.rim,
        };
        draw_circle(pm, px, py, 4.4 * cam.unit, mark_col);
    }
    // 滚成球时露出的两只俏皮小耳尖
    for &sign in &[-1.0f32, 1.0] {
        let ea = ang + sign * 0.45 - PI * 0.5;
        let bx = center.x + ea.cos() * r * 0.72;
        let by = center.y + ea.sin() * r * 0.72;
        let tx = center.x + ea.cos() * (r + 5.8 * cam.unit);
        let ty = center.y + ea.sin() * (r + 5.8 * cam.unit);
        let sx = center.x + (ea + sign * 0.35).cos() * r * 0.78;
        let sy = center.y + (ea + sign * 0.35).sin() * r * 0.78;
        draw_rounded_triangle(pm, (bx, by), (tx, ty), (sx, sy), pal.fur, 2.0 * cam.unit);
    }
}

/// 均匀圆核贴纸描边合成：在猫整体剪影外围生成丝滑的 #F6F6F3 贴纸白边，再叠加猫本体
fn composite_with_sticker_outline(
    src: &Pixmap,
    dst: &mut Pixmap,
    offsets: &[(i32, i32)],
) {
    let w = src.width() as i32;
    let h = src.height() as i32;
    let sdata = src.data();

    // 1. 求非透明像素紧致包围盒，避免遍历整张空画布
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, -1, -1);
    for y in 0..h {
        let row = (y * w * 4) as usize;
        for x in 0..w {
            if sdata[row + (x as usize) * 4 + 3] > 12 {
                if x < min_x { min_x = x; }
                if x > max_x { max_x = x; }
                if y < min_y { min_y = y; }
                if y > max_y { max_y = y; }
            }
        }
    }
    if max_x < min_x {
        return;
    }

    let pad = 5;
    let x0 = (min_x - pad).max(0);
    let y0 = (min_y - pad).max(0);
    let x1 = (max_x + pad).min(w - 1);
    let y1 = (max_y + pad).min(h - 1);

    // 贴纸米白色 #F6F6F3 (246, 246, 243)
    let (br, bg, bb) = (246u32, 246u32, 243u32);
    let ddata = dst.data_mut();

    for y in y0..=y1 {
        for x in x0..=x1 {
            let idx = ((y * w + x) * 4) as usize;
            let sa = sdata[idx + 3];

            // 计算圆核内最大 alpha 作为外描边覆盖率
            let mut max_a = sa;
            if max_a < 255 {
                for &(dx, dy) in offsets {
                    let nx = x + dx;
                    let ny = y + dy;
                    if nx >= min_x && nx <= max_x && ny >= min_y && ny <= max_y {
                        let a = sdata[((ny * w + nx) * 4) as usize + 3];
                        if a > max_a {
                            max_a = a;
                            if max_a == 255 {
                                break;
                            }
                        }
                    }
                }
            }

            // 先将贴纸白边混合到 dst（覆盖在阴影之上）
            if max_a > 0 {
                let oa = max_a as u32;
                let sr = (br * oa + 127) / 255;
                let sg = (bg * oa + 127) / 255;
                let sb = (bb * oa + 127) / 255;
                blend_premul_over(ddata, idx, sr as u8, sg as u8, sb as u8, max_a);
            }
            // 再将猫本体像素混合到贴纸白边之上
            if sa > 0 {
                blend_premul_over(
                    ddata,
                    idx,
                    sdata[idx],
                    sdata[idx + 1],
                    sdata[idx + 2],
                    sa,
                );
            }
        }
    }
}

#[inline]
fn blend_premul_over(dst: &mut [u8], idx: usize, sr: u8, sg: u8, sb: u8, sa: u8) {
    if sa == 255 {
        dst[idx] = sr;
        dst[idx + 1] = sg;
        dst[idx + 2] = sb;
        dst[idx + 3] = 255;
        return;
    }
    let inv = 255u32 - sa as u32;
    dst[idx] = (sr as u32 + (dst[idx] as u32 * inv + 127) / 255).min(255) as u8;
    dst[idx + 1] = (sg as u32 + (dst[idx + 1] as u32 * inv + 127) / 255).min(255) as u8;
    dst[idx + 2] = (sb as u32 + (dst[idx + 2] as u32 * inv + 127) / 255).min(255) as u8;
    dst[idx + 3] = (sa as u32 + (dst[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
}

/// 前景氛围粒子（睡觉 zZZ / 轻摇爱心 / 猛摇旋转金星）
fn draw_foreground_fx(pm: &mut Pixmap, cam: &Camera, state: &RenderState) {
    let t = state.total_time;
    match state.action {
        CatAction::Sleep => {
            for i in 0..3 {
                let cycle = (t * 0.55 + i as f32 * 0.33).fract();
                let x = cam.cx + 18.0 + cycle * 24.0 + (cycle * 6.0).sin() * 4.0;
                let y = cam.cy - 22.0 - cycle * 44.0;
                let s = 4.5 + cycle * 5.0;
                let a = ((1.0 - (cycle * 2.0 - 1.0).abs()) * 230.0) as u8;
                draw_letter_z(pm, x, y, s, rgba(130, 178, 255, a));
            }
        }
        CatAction::Purr360 => {
            for i in 0..3 {
                let cycle = (t * 1.1 + i as f32 * 0.33).fract();
                let x = cam.cx + ((i as f32 - 1.0) * 26.0) + (cycle * 5.0).sin() * 6.0;
                let y = cam.cy - 24.0 - cycle * 42.0;
                let a = ((1.0 - cycle) * 240.0) as u8;
                draw_heart(pm, x, y, 5.5 + (1.0 - cycle) * 2.5, rgba(255, 110, 152, a));
            }
        }
        CatAction::SpinFall => {
            for i in 0..3 {
                let ang = t * 6.5 + i as f32 * (2.0 * PI / 3.0);
                let x = cam.cx + ang.cos() * 32.0;
                let y = cam.cy - 26.0 + ang.sin() * 11.0;
                draw_star(pm, x, y, 6.2, rgba(255, 224, 72, 245));
            }
        }
        _ => {}
    }
}

fn unpremultiply_in_place(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            px[0] = ((px[0] as f32 / af).min(255.0)) as u8;
            px[1] = ((px[1] as f32 / af).min(255.0)) as u8;
            px[2] = ((px[2] as f32 / af).min(255.0)) as u8;
        }
    }
}

fn with_alpha(mut c: Color, a: u8) -> Color {
    c.set_alpha(a as f32 / 255.0);
    c
}

fn solid_paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

fn draw_circle(pm: &mut Pixmap, x: f32, y: f32, r: f32, color: Color) {
    if r <= 0.2 {
        return;
    }
    if let Some(path) = PathBuilder::from_circle(x, y, r) {
        pm.fill_path(&path, &solid_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_ellipse(pm: &mut Pixmap, cx: f32, cy: f32, rx: f32, ry: f32, color: Color) {
    if rx <= 0.2 || ry <= 0.2 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0) else {
        return;
    };
    if let Some(path) = PathBuilder::from_oval(rect) {
        pm.fill_path(&path, &solid_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_round_stroke(pm: &mut Pixmap, pts: &[(f32, f32)], width: f32, color: Color) {
    if pts.len() < 2 || width <= 0.2 {
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        pb.line_to(x, y);
    }
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &solid_paint(color), &stroke, Transform::identity(), None);
    }
}

fn draw_rounded_triangle(
    pm: &mut Pixmap,
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    color: Color,
    round_stroke: f32,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(a.0, a.1);
    pb.line_to(b.0, b.1);
    pb.line_to(c.0, c.1);
    pb.close();
    if let Some(path) = pb.finish() {
        let paint = solid_paint(color);
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        let stroke = Stroke {
            width: round_stroke,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_arc_eye(pm: &mut Pixmap, cx: f32, cy: f32, half_w: f32, arch_h: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - half_w, cy);
    pb.quad_to(cx, cy + arch_h * 2.0, cx + half_w, cy);
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: 2.6,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &solid_paint(color), &stroke, Transform::identity(), None);
    }
}

fn draw_dizzy_spiral(pm: &mut Pixmap, cx: f32, cy: f32, max_r: f32, color: Color, phase: f32) {
    let mut pb = PathBuilder::new();
    let steps = 20;
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let a = phase + u * 3.4 * PI;
        let r = u * max_r;
        let x = cx + a.cos() * r;
        let y = cy + a.sin() * r;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: 1.9,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &solid_paint(color), &stroke, Transform::identity(), None);
    }
}

fn draw_letter_z(pm: &mut Pixmap, x: f32, y: f32, s: f32, color: Color) {
    draw_round_stroke(
        pm,
        &[
            (x - s * 0.5, y - s * 0.5),
            (x + s * 0.5, y - s * 0.5),
            (x - s * 0.5, y + s * 0.5),
            (x + s * 0.5, y + s * 0.5),
        ],
        2.3,
        color,
    );
}

fn draw_heart(pm: &mut Pixmap, x: f32, y: f32, s: f32, color: Color) {
    draw_circle(pm, x - s * 0.35, y - s * 0.15, s * 0.42, color);
    draw_circle(pm, x + s * 0.35, y - s * 0.15, s * 0.42, color);
    draw_rounded_triangle(
        pm,
        (x - s * 0.72, y),
        (x + s * 0.72, y),
        (x, y + s * 0.85),
        color,
        1.2,
    );
}

fn draw_star(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    for i in 0..10 {
        let a = i as f32 * PI / 5.0 - PI * 0.5;
        let rad = if i % 2 == 0 { r } else { r * 0.44 };
        let x = cx + a.cos() * rad;
        let y = cy + a.sin() * rad;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    if let Some(path) = pb.finish() {
        pm.fill_path(&path, &solid_paint(color), FillRule::Winding, Transform::identity(), None);
    }
}
