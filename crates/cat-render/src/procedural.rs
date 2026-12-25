use cat_core::SpriteSheetMeta;

/// 生成内置占位像素猫精灵图（256x960 RGBA8，4列×15行，每帧 64x64）
/// 行 0..=7: 8方向移动 (E, SE, S, SW, W, NW, N, NE)
/// 行 8: idle, 行 9: rest, 行 10: click_left, 行 11: click_right,
/// 行 12: click_middle, 行 13: scroll_up(0-1) / scroll_down(2-3), 行 14: shake
pub fn generate_builtin_cat_sheet() -> (u32, u32, Vec<u8>, SpriteSheetMeta) {
    let meta = SpriteSheetMeta::builtin_default();
    let width = meta.sheet_width;
    let height = meta.sheet_height;
    let mut buf = vec![0u8; (width * height * 4) as usize];

    for row in 0..15u32 {
        for col in 0..4u32 {
            let mut grid = [[0u8; 16]; 16];
            draw_cat_grid(&mut grid, row, col);
            let palette = row_palette(row, col);
            blit_grid_4x(&mut buf, width, col * 64, row * 64, &grid, &palette);
        }
    }

    (width, height, buf, meta)
}

type Rgba = [u8; 4];

// 颜色索引：
// 0 = 透明
// 1 = 轮廓深棕黑
// 2 = 主体毛色
// 3 = 阴影/条纹色
// 4 = 肚皮/脸颊浅色
// 5 = 耳内/腮红粉色
// 6 = 眼睛高光/眼白
// 7 = 项圈/特效高光色
fn row_palette(row: u32, col: u32) -> [Rgba; 8] {
    let outline: Rgba = [32, 26, 36, 255];
    let belly: Rgba = [255, 248, 236, 255];
    let blush: Rgba = [255, 165, 185, 255];
    let eye: Rgba = [42, 36, 48, 255];

    let (body, stripe, accent): (Rgba, Rgba, Rgba) = match row {
        // 8 方向移动：橘白主色 + 不同色项圈便于直观分辨 8 方向
        0 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [255, 92, 92, 255],
        ), // E  红
        1 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [255, 152, 56, 255],
        ), // SE 橙
        2 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [248, 214, 62, 255],
        ), // S  黄
        3 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [96, 210, 118, 255],
        ), // SW 绿
        4 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [64, 198, 224, 255],
        ), // W  青
        5 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [88, 142, 255, 255],
        ), // NW 蓝
        6 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [164, 112, 255, 255],
        ), // N  紫
        7 => (
            [255, 188, 102, 255],
            [224, 134, 52, 255],
            [245, 116, 196, 255],
        ), // NE 粉
        // idle / rest
        8 => (
            [255, 194, 116, 255],
            [224, 140, 64, 255],
            [255, 108, 122, 255],
        ),
        9 => (
            [236, 188, 134, 255],
            [198, 142, 86, 255],
            [134, 188, 255, 255],
        ),
        // left / right / middle clicks
        10 => (
            [255, 200, 96, 255],
            [232, 142, 44, 255],
            [255, 232, 72, 255],
        ),
        11 => (
            [255, 182, 132, 255],
            [224, 126, 76, 255],
            [255, 118, 174, 255],
        ),
        12 => (
            [255, 202, 128, 255],
            [226, 144, 72, 255],
            [90, 235, 245, 255],
        ),
        // scroll up (0-1) / down (2-3)
        13 => (
            [255, 192, 110, 255],
            [224, 138, 58, 255],
            if col < 2 {
                [98, 236, 138, 255]
            } else {
                [102, 176, 255, 255]
            },
        ),
        // shake (头晕变色闪烁)
        _ => (
            if col.is_multiple_of(2) {
                [255, 152, 102, 255]
            } else {
                [255, 178, 112, 255]
            },
            [218, 92, 58, 255],
            [255, 238, 88, 255],
        ),
    };

    [
        [0, 0, 0, 0],
        outline,
        body,
        stripe,
        belly,
        blush,
        eye,
        accent,
    ]
}

fn set_px(g: &mut [[u8; 16]; 16], x: i32, y: i32, c: u8) {
    if (0..16).contains(&x) && (0..16).contains(&y) {
        g[y as usize][x as usize] = c;
    }
}

fn fill_rect(g: &mut [[u8; 16]; 16], x0: i32, y0: i32, x1: i32, y1: i32, c: u8) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            set_px(g, x, y, c);
        }
    }
}

fn add_outline(g: &mut [[u8; 16]; 16]) {
    let orig = *g;
    for y in 0..16i32 {
        for x in 0..16i32 {
            if orig[y as usize][x as usize] != 0 {
                continue;
            }
            let neighbor = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| {
                let nx = x + dx;
                let ny = y + dy;
                (0..16).contains(&nx)
                    && (0..16).contains(&ny)
                    && orig[ny as usize][nx as usize] != 0
            });
            if neighbor {
                g[y as usize][x as usize] = 1;
            }
        }
    }
}

fn draw_cat_grid(g: &mut [[u8; 16]; 16], row: u32, col: u32) {
    let bob = if col % 2 == 1 { -1 } else { 0 };
    match row {
        // 0..=7: 8 方向移动
        0..=7 => {
            let (look_x, look_y): (i32, i32) = match row {
                0 => (1, 0),   // E
                1 => (1, 1),   // SE
                2 => (0, 1),   // S
                3 => (-1, 1),  // SW
                4 => (-1, 0),  // W
                5 => (-1, -1), // NW
                6 => (0, -1),  // N
                _ => (1, -1),  // NE
            };
            let stride = match col {
                0 => -1,
                1 => 0,
                2 => 1,
                _ => 0,
            };
            // 身体
            fill_rect(g, 4, 8 + bob, 11, 12 + bob, 2);
            fill_rect(g, 6, 9 + bob, 9, 12 + bob, 4);
            // 背部虎斑条纹
            set_px(g, 5, 9 + bob, 3);
            set_px(g, 10, 9 + bob, 3);
            // 头部（随朝向偏移）
            let hx = 4 + look_x;
            let hy = 3 + bob + (look_y.clamp(-1, 0));
            fill_rect(g, hx, hy, hx + 7, hy + 4, 2);
            // 猫耳
            set_px(g, hx + 1, hy - 1, 2);
            set_px(g, hx + 1, hy, 5);
            set_px(g, hx + 6, hy - 1, 2);
            set_px(g, hx + 6, hy, 5);
            // 项圈（8 方向区分色）
            fill_rect(g, 5, 8 + bob, 10, 8 + bob, 7);
            // 如果朝北则画后脑勺条纹，否则画眼睛与腮红
            if row == 6 {
                set_px(g, hx + 3, hy + 1, 3);
                set_px(g, hx + 4, hy + 1, 3);
                set_px(g, hx + 3, hy + 2, 3);
                set_px(g, hx + 4, hy + 2, 3);
            } else {
                let ex = hx + 2 + look_x.clamp(-1, 1);
                let ey = hy + 2 + look_y.clamp(0, 1);
                set_px(g, ex, ey, 6);
                set_px(g, ex + 3, ey, 6);
                set_px(g, ex + 1, ey + 1, 5);
                set_px(g, ex + 2, ey + 1, 5);
            }
            // 四条交替奔跑的小爪子
            let paw_y = 13 + bob;
            set_px(g, 5 + stride, paw_y, 4);
            set_px(g, 10 - stride, paw_y, 4);
            set_px(g, 7 - stride, paw_y - (col % 2) as i32, 4);
            // 尾巴（画在反方向一侧，随帧摆动）
            let tx = if look_x >= 0 { 2 } else { 13 };
            let tw = if col.is_multiple_of(2) { 0 } else { -1 };
            set_px(g, tx, 10 + bob, 3);
            set_px(g, tx, 9 + bob + tw, 2);
            set_px(g, tx + if look_x >= 0 { -1 } else { 1 }, 8 + bob + tw, 2);
        }
        // 8: Idle（端坐眨眼）
        8 => {
            let breathe = if col == 2 { 1 } else { 0 };
            fill_rect(g, 4, 8 + breathe, 11, 13, 2);
            fill_rect(g, 6, 9 + breathe, 9, 13, 4);
            fill_rect(g, 4, 3 + breathe, 11, 7 + breathe, 2);
            set_px(g, 5, 2 + breathe, 2);
            set_px(g, 5, 3 + breathe, 5);
            set_px(g, 10, 2 + breathe, 2);
            set_px(g, 10, 3 + breathe, 5);
            fill_rect(g, 5, 8 + breathe, 10, 8 + breathe, 7);
            if col == 3 {
                // 眨眼帧
                set_px(g, 6, 5 + breathe, 3);
                set_px(g, 9, 5 + breathe, 3);
            } else {
                set_px(g, 6, 5 + breathe, 6);
                set_px(g, 9, 5 + breathe, 6);
            }
            set_px(g, 7, 6 + breathe, 5);
            set_px(g, 8, 6 + breathe, 5);
            // 尾巴慢摇
            let tail_shift = if col.is_multiple_of(2) { 0 } else { 1 };
            set_px(g, 12, 12, 2);
            set_px(g, 13, 11 - tail_shift, 2);
            set_px(g, 13, 10 - tail_shift, 3);
        }
        // 9: Rest（团成球睡觉 + Zzz）
        9 => {
            let puff = if col.is_multiple_of(2) { 0 } else { 1 };
            fill_rect(g, 3, 9 + puff, 12, 13, 2);
            fill_rect(g, 4, 8 + puff, 11, 12, 2);
            fill_rect(g, 5, 11, 9, 13, 4);
            set_px(g, 5, 7 + puff, 2);
            set_px(g, 9, 7 + puff, 2);
            // 闭眼线
            set_px(g, 5, 10 + puff, 6);
            set_px(g, 6, 10 + puff, 6);
            set_px(g, 9, 10 + puff, 6);
            set_px(g, 10, 10 + puff, 6);
            // 漂浮 Z
            let zy = 5 - (col as i32);
            set_px(g, 12, zy, 7);
            set_px(g, 13, zy, 7);
            set_px(g, 12, zy + 1, 7);
            set_px(g, 13, zy + 2, 7);
        }
        // 10: LeftClick（左爪猛拍 + 金色星花）
        10 => {
            fill_rect(g, 4, 8, 11, 13, 2);
            fill_rect(g, 6, 9, 9, 13, 4);
            fill_rect(g, 4, 3, 11, 7, 2);
            set_px(g, 5, 2, 2);
            set_px(g, 10, 2, 2);
            set_px(g, 6, 5, 6);
            set_px(g, 9, 5, 6);
            set_px(g, 7, 6, 5);
            // 伸出的拍爪
            let reach = (col as i32).min(2);
            fill_rect(g, 2 - reach.min(1), 9 - reach, 4, 11 - reach, 4);
            // 拍击星花
            set_px(g, 1, 5 + (col as i32 % 2), 7);
            set_px(g, 2, 4, 7);
            set_px(g, 1, 7, 7);
        }
        // 11: RightClick（右爪挥手 + 粉色心花）
        11 => {
            fill_rect(g, 4, 8, 11, 13, 2);
            fill_rect(g, 6, 9, 9, 13, 4);
            fill_rect(g, 4, 3, 11, 7, 2);
            set_px(g, 5, 2, 2);
            set_px(g, 10, 2, 2);
            set_px(g, 6, 5, 6);
            set_px(g, 9, 5, 6);
            set_px(g, 8, 6, 5);
            let wave = if col.is_multiple_of(2) { 0 } else { 1 };
            fill_rect(g, 11, 7 - wave, 13, 9 - wave, 4);
            set_px(g, 13, 4 - wave, 7);
            set_px(g, 14, 5 - wave, 7);
            set_px(g, 12, 4 - wave, 7);
        }
        // 12: MiddleClick（小跳 + 青色闪光）
        12 => {
            let jump = match col {
                1 | 2 => -2,
                _ => 0,
            };
            fill_rect(g, 4, 8 + jump, 11, 12 + jump, 2);
            fill_rect(g, 6, 9 + jump, 9, 12 + jump, 4);
            fill_rect(g, 4, 3 + jump, 11, 7 + jump, 2);
            set_px(g, 5, 2 + jump, 2);
            set_px(g, 10, 2 + jump, 2);
            set_px(g, 6, 5 + jump, 6);
            set_px(g, 9, 5 + jump, 6);
            set_px(g, 2, 4 + jump, 7);
            set_px(g, 13, 4 + jump, 7);
            set_px(g, 7, 1 + jump.max(-1), 7);
        }
        // 13: ScrollUp (col 0..2) / ScrollDown (col 2..4)
        13 => {
            let up = col < 2;
            let shift = if up { -1 } else { 1 };
            fill_rect(g, 4, 8, 11, 13, 2);
            fill_rect(g, 6, 9, 9, 13, 4);
            fill_rect(g, 4, 3 + shift.min(0), 11, 7 + shift.min(0), 2);
            set_px(g, 5, 2 + shift.min(0), 2);
            set_px(g, 10, 2 + shift.min(0), 2);
            set_px(g, 6, 5 + shift, 6);
            set_px(g, 9, 5 + shift, 6);
            // 方向指示粒子
            let ay = if up {
                1 + (col as i32 % 2)
            } else {
                13 - (col as i32 % 2)
            };
            set_px(g, 7, ay, 7);
            set_px(g, 8, ay, 7);
        }
        // 14: Shake（左右狂甩 + 晕眩眼 + 旋转星星）
        _ => {
            let sway = match col {
                0 => -1,
                1 => 1,
                2 => -1,
                _ => 1,
            };
            fill_rect(g, 4 + sway, 8, 11 + sway, 13, 2);
            fill_rect(g, 6 + sway, 9, 9 + sway, 13, 4);
            fill_rect(g, 4 - sway, 3, 11 - sway, 7, 2);
            set_px(g, 5 - sway, 2, 2);
            set_px(g, 10 - sway, 2, 2);
            // 晕眩大眼
            set_px(g, 6 - sway, 5, 7);
            set_px(g, 9 - sway, 5, 7);
            set_px(g, 7 - sway, 6, 6);
            set_px(g, 8 - sway, 6, 6);
            // 头顶绕圈星星
            let star_x = 3 + ((col * 3) as i32 % 10);
            set_px(g, star_x, 1, 7);
            set_px(g, 14 - star_x, 2, 7);
        }
    }

    add_outline(g);
}

fn blit_grid_4x(
    buf: &mut [u8],
    sheet_width: u32,
    ox: u32,
    oy: u32,
    grid: &[[u8; 16]; 16],
    palette: &[Rgba; 8],
) {
    for gy in 0..16u32 {
        for gx in 0..16u32 {
            let idx = grid[gy as usize][gx as usize] as usize;
            let rgba = palette[idx.min(7)];
            if rgba[3] == 0 {
                continue;
            }
            for dy in 0..4u32 {
                for dx in 0..4u32 {
                    let px = ox + gx * 4 + dx;
                    let py = oy + gy * 4 + dy;
                    let off = ((py * sheet_width + px) * 4) as usize;
                    buf[off..off + 4].copy_from_slice(&rgba);
                }
            }
        }
    }
}
