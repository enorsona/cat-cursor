//! Inspect the actual composited texture, including the outline, at 2x.
use cat_core::{
    CatAction, CatCoat, CatWorld, FollowTuning, GlobalInput, MouseButton, MovementProfile,
    PhysicsParams, RenderState,
};
use cat_render::rig::{GROUND_Y, ProceduralCatRig, RIG_TEX_SIZE};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

fn frame(action: CatAction, yaw: f32, phase: f32) -> Vec<u8> {
    frame_with_coat(CatCoat::default(), action, yaw, phase)
}

fn frame_with_coat(coat: CatCoat, action: CatAction, yaw: f32, phase: f32) -> Vec<u8> {
    let s = RenderState {
        coat,
        action,
        yaw,
        action_progress: phase,
        roll_angle: TAU * phase,
        gait_phase: TAU * phase,
        ..CatWorld::new(PhysicsParams::default()).snapshot()
    };
    ProceduralCatRig::new().render_frame(&s).to_vec()
}

fn height(pixels: &[u8]) -> usize {
    pixels
        .as_chunks::<{ 4 * RIG_TEX_SIZE as usize }>()
        .0
        .iter()
        .filter(|row| {
            row.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 220 && p[0] < 32)
        })
        .count()
}

#[test]
fn sleep_folds_the_body_down_against_the_ground() {
    let standing = height(&frame(CatAction::Idle, 0.75 * PI, 0.0));
    let sleeping = height(&frame(CatAction::Sleep, 0.75 * PI, 0.0));
    assert!(
        sleeping * 10 < standing * 7,
        "standing {standing}, sleeping {sleeping}"
    );
}

#[test]
fn rolling_turns_the_face_away_before_it_comes_back_into_view() {
    let amber = |phase| {
        frame_with_coat(CatCoat::Black, CatAction::Roll, FRAC_PI_2, phase)
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 170 && p[1] > 130 && p[2] < 100 && p[3] > 200)
            .count()
    };
    let hidden = amber(0.4);
    let visible = amber(0.8);
    assert!(
        hidden < 8 && visible > 60,
        "hidden {hidden}, visible {visible}"
    );
}

#[test]
fn fast_runs_and_turns_fit_in_the_texture() {
    let side = RIG_TEX_SIZE as usize;
    for yaw in [0.0, FRAC_PI_2, PI, -FRAC_PI_2] {
        for (action, phase) in [
            (CatAction::Idle, 0.0),
            (CatAction::Run, 0.4),
            (CatAction::SpinFall, 0.78),
        ] {
            let img = frame(action, yaw, phase);
            for (i, p) in img.as_chunks::<4>().0.iter().enumerate() {
                if i / side == 0 || i / side == side - 1 || i % side == 0 || i % side == side - 1 {
                    assert!(p[3] < 10, "{action:?} clipped at {i}, yaw={yaw}");
                }
            }
        }
    }
}

#[test]
fn turning_away_hides_both_eyes() {
    let amber = |yaw| {
        frame_with_coat(CatCoat::Black, CatAction::Idle, yaw, 0.0)
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 170 && p[1] > 130 && p[2] < 100 && p[3] > 200)
            .count()
    };
    assert!(amber(FRAC_PI_2) > 130);
    assert!(amber(0.0) > 12 && amber(0.0) < amber(FRAC_PI_2) / 2);
    assert_eq!(amber(-FRAC_PI_2), 0);
}

#[test]
fn sitting_down_blends_from_the_last_pose_even_when_interrupted() {
    let mut rig = ProceduralCatRig::new();
    let mut s = CatWorld::new(PhysicsParams::default()).snapshot();
    s.yaw = 0.75 * PI;
    let before = rig.render_frame(&s).to_vec();
    s.total_time += 1. / 60.;
    s.action = CatAction::Sit;
    let first = rig.render_frame(&s).to_vec();
    let delta = |a: &[u8], b: &[u8]| {
        a.iter()
            .zip(b)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)))
            .sum::<u64>()
    };
    let full = frame(CatAction::Sit, s.yaw, 0.);
    assert!(delta(&before, &first) * 8 < delta(&before, &full));
    s.total_time += 0.16;
    let mid = rig.render_frame(&s).to_vec();
    s.total_time += 1. / 60.;
    s.action = CatAction::Walk;
    assert!(delta(&mid, rig.render_frame(&s)) * 3 < delta(&before, &full));
}

#[test]
fn tabby_keeps_its_head_stripes_when_facing_away() {
    let state = RenderState {
        coat: cat_core::CatCoat::Orange,
        yaw: -FRAC_PI_2,
        ..CatWorld::new(PhysicsParams::default()).snapshot()
    };
    let mut rig = ProceduralCatRig::new();
    let pixels = rig.render_frame(&state);
    // The raised tail can hide the centre stripe. Check the outer one
    // above the shoulder and away from the tail.
    let side = RIG_TEX_SIZE as usize;
    let rows = pixels
        .chunks_exact(4 * side)
        .take(215)
        .skip(159)
        .filter(|row| {
            row[4 * (side / 2 - 25)..4 * (side / 2 - 14)]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 180 && p[0] < 219 && p[1] < 118 && p[2] < 45 && p[3] > 250)
        })
        .count();
    assert!(rows >= 16, "visible head stripe in {rows} rows");
}

#[test]
fn maine_coon_has_a_full_tail_and_ear_tufts_in_silhouette() {
    let mask = |coat, yaw, action| {
        let s = RenderState {
            coat,
            yaw,
            action,
            ..CatWorld::new(Default::default()).snapshot()
        };
        let mut rig = ProceduralCatRig::new();
        rig.render_frame(&s)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3] > 200)
            .collect::<Vec<_>>()
    };
    // From the front the silver cat's ear tips flare out to the sides.
    // Offset the seated head's yaw and measure each tip separately.
    let ears = |coat| {
        let seated = mask(coat, FRAC_PI_2 + 0.47, CatAction::Sit);
        let side = RIG_TEX_SIZE as usize;
        let tip = |left: bool| {
            seated
                .iter()
                .enumerate()
                .find(|(i, p)| **p && (i % side < side / 2) == left)
                .map(|(i, _)| i % side)
                .unwrap()
        };
        tip(false) - tip(true)
    };
    let silver = ears(CatCoat::MaineCoon);
    let orange = ears(CatCoat::Orange);
    assert!(silver > orange + 17, "ear spacing {silver} vs {orange}");
    let tail_area = |coat| {
        mask(coat, PI, CatAction::Idle)
            .as_chunks::<{ RIG_TEX_SIZE as usize }>()
            .0
            .iter()
            .map(|row| {
                row[RIG_TEX_SIZE as usize / 2 + 64..]
                    .iter()
                    .filter(|px| **px)
                    .count()
            })
            .sum::<usize>()
    };
    let short = tail_area(CatCoat::Orange);
    let plume = tail_area(CatCoat::MaineCoon);
    assert!(plume > short * 3 / 2 && short > 0, "{short} vs {plume}");
}

#[test]
fn extended_plume_fits_at_full_stride_in_both_directions() {
    let side = RIG_TEX_SIZE as usize;
    for yaw in [0., PI] {
        let mut state = CatWorld::new(Default::default()).snapshot();
        state.action = CatAction::Run;
        state.stride_scale = 1.8;
        state.yaw = yaw;
        let mut reach = |coat| {
            state.coat = coat;
            let mut rig = ProceduralCatRig::new();
            (0..12)
                .map(|i| {
                    state.gait_phase = TAU * i as f32 / 12.;
                    rig.render_frame(&state)
                        .chunks_exact(4 * side)
                        .filter_map(|row| {
                            let pixels = row.as_chunks::<4>().0;
                            if yaw == 0. {
                                pixels.iter().position(|p| p[3] > 12)
                            } else {
                                pixels.iter().rposition(|p| p[3] > 12).map(|x| side - 1 - x)
                            }
                        })
                        .min()
                        .unwrap()
                })
                .min()
                .unwrap()
        };
        let short = reach(CatCoat::Orange);
        let long = reach(CatCoat::MaineCoon);
        assert!(
            long > 0 && long + 18 < short,
            "margin {long} vs {short} at {yaw}"
        );
    }
}

fn pointer_stays_clear_when_moving_up_screen(
    follow: FollowTuning,
    cat_scale: f32,
    run: f32,
    swipe: bool,
) {
    let mut world = CatWorld::new(PhysicsParams::default());
    world.push_input(GlobalInput::PointerMove { x: 300., y: 300. });
    world.set_scale(cat_scale);
    world.set_movement(MovementProfile {
        run,
        ..MovementProfile::default()
    });
    world.set_follow(follow);
    for i in 0..240 {
        world.push_input(GlobalInput::PointerMove {
            x: 300.,
            y: 300. - 100. * i as f32 / 60.,
        });
        world.step(1. / 60.);
    }
    if swipe {
        world.push_input(GlobalInput::MouseDown(MouseButton::Left));
        world.push_input(GlobalInput::MouseUp(MouseButton::Left));
        for _ in 0..12 {
            world.step(1. / 60.);
        }
    }
    let state = world.snapshot();
    let angle_error = (state.yaw + FRAC_PI_2).rem_euclid(TAU);
    assert!(
        angle_error.min(TAU - angle_error) < 0.2,
        "cat should face up-screen, yaw {}",
        state.yaw
    );
    let mut rig = ProceduralCatRig::new();
    let pixels = rig.render_frame(&state);
    let side = RIG_TEX_SIZE as f32;
    let origin = [side * 0.5, GROUND_Y * 2.];
    let texels_per_pixel = 2. / cat_scale;
    let px = origin[0] + (state.cursor_pos.0 - state.cat_pos.0) * texels_per_pixel;
    let py = origin[1] + (state.cursor_pos.1 - state.cat_pos.1) * texels_per_pixel;
    let radius = (2. * texels_per_pixel).round() as i32;
    let mut covered = 0;
    let mut total = 0;
    for y in (py.round() as i32 - radius)..=(py.round() as i32 + radius) {
        for x in (px.round() as i32 - radius)..=(px.round() as i32 + radius) {
            if x < 0 || y < 0 || x >= RIG_TEX_SIZE as i32 || y >= RIG_TEX_SIZE as i32 {
                continue;
            }
            total += 1;
            let i = (y as usize * RIG_TEX_SIZE as usize + x as usize) * 4;
            covered += usize::from(pixels[i + 3] > 0);
        }
    }
    assert!(total > 0, "pointer should project inside the rig texture");
    assert_eq!(covered, 0, "{covered}/{total} pointer texels are covered");
}

#[test]
fn close_follow_clears_the_head_when_the_pointer_moves_up_screen() {
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: 10.,
            give_way_scale: 0.,
        },
        0.5,
        8000.,
        false,
    );
}

#[test]
fn close_follow_keeps_the_pointer_clear_during_a_swipe() {
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: 10.,
            give_way_scale: 0.,
        },
        0.5,
        8000.,
        true,
    );
}

#[test]
fn tracked_follow_clears_the_head_when_the_pointer_moves_up_screen() {
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            track_path: true,
            fatigue: 0.,
            keep_distance: 32.,
            give_way_scale: 0.,
        },
        1.,
        650.,
        false,
    );
}

#[test]
fn tracked_close_follow_clears_the_head_when_the_pointer_moves_up_screen() {
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            track_path: true,
            fatigue: 0.,
            keep_distance: 10.,
            give_way_scale: 0.,
        },
        0.5,
        650.,
        false,
    );
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            track_path: true,
            fatigue: 0.,
            keep_distance: 10.,
            give_way_scale: 0.,
        },
        0.5,
        650.,
        true,
    );
    pointer_stays_clear_when_moving_up_screen(
        FollowTuning {
            keep_distance: 10.,
            ..FollowTuning::default()
        },
        0.5,
        650.,
        false,
    );
}
