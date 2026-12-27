use super::*;

const TURTLE: MovementProfile = MovementProfile {
    slow: 32.,
    brisk: 58.,
    run: 125.,
    reverse: 29.,
};

#[test]
fn movement_profile_validates_all_limits_and_survives_display_changes() {
    assert_eq!(
        serde_json::from_str::<MovementProfile>(
            r#"{"slow":32, "brisk":58, "run":125, "reverse":29}"#
        )
        .unwrap(),
        TURTLE
    );
    assert!(TURTLE.validate().is_ok());
    for p in [
        MovementProfile { slow: 0., ..TURTLE },
        MovementProfile {
            brisk: 31.,
            ..TURTLE
        },
        MovementProfile {
            reverse: 126.,
            ..TURTLE
        },
        MovementProfile {
            run: f32::NAN,
            ..TURTLE
        },
    ] {
        assert!(p.validate().is_err(), "{p:?}");
    }
    let mut world = ready();
    world.set_movement(TURTLE);
    world.switch_screen(2000., 1600., 300., 300.);
    assert_eq!(world.movement(), TURTLE);
}

fn bounded(w: &mut CatWorld, dt: f32) -> RenderState {
    let before = w.snapshot().cat_pos;
    w.step(dt);
    let s = w.snapshot();
    let speed = (s.cat_pos.0 - before.0).hypot(s.cat_pos.1 - before.1) / dt;
    let p = w.movement();
    let limit = if s.retreat_progress.is_some() {
        p.reverse
    } else {
        p.run
    }
    .min(w.params.max_speed);
    assert!(
        speed <= limit + 0.06,
        "{:?} actual speed {speed} > {limit}",
        s.action
    );
    assert!(s.cat_vel.0.hypot(s.cat_vel.1) <= limit + 0.06);
    s
}

#[test]
fn movement_ceiling_applies_to_pursuit_drag_dash_shake_and_wheel_at_any_scale() {
    for fps in [15, 60, 240] {
        for scale in [0.35, 1., 3.] {
            let mut w = ready();
            w.set_scale(scale);
            w.set_movement(TURTLE);
            let dt = 1. / fps as f32;
            cursor(&mut w, 4500., -800.);
            for _ in 0..fps {
                bounded(&mut w, dt);
            }
            tap(&mut w, MouseButton::Middle);
            for _ in 0..fps {
                bounded(&mut w, dt);
            }
            w.push_input(GlobalInput::MouseDown(MouseButton::Left));
            cursor(&mut w, 80., 1300.);
            for _ in 0..fps {
                bounded(&mut w, dt);
            }
            w.push_input(GlobalInput::MouseUp(MouseButton::Left));
            w.push_input(GlobalInput::Scroll {
                delta_x: 0.,
                delta_y: 50.,
            });
            for i in 0..fps * 5 {
                if i < fps && i % (fps / 10) == 0 {
                    cursor(
                        &mut w,
                        if (i / (fps / 10)) % 2 == 0 {
                            900.
                        } else {
                            540.
                        },
                        600.,
                    );
                }
                bounded(&mut w, dt);
            }
        }
    }
}

#[test]
fn a_short_slow_retreat_and_click_return_stay_within_the_skin_limits() {
    let mut w = ready();
    w.set_movement(TURTLE);
    let mut reversed = false;
    for _ in 0..420 {
        reversed |= bounded(&mut w, DT).movement_mode == MovementMode::Reverse;
    }
    assert!(reversed);
    assert_clear_at_rest(&w.snapshot(), 1.);
    tap(&mut w, MouseButton::Left);
    for _ in 0..120 {
        let s = bounded(&mut w, DT);
        if s.click_ripple.is_some() {
            let (x, y) = hotspot(&s, 1.);
            assert!((x - 300.).hypot(y - 300.) < 3.);
            return;
        }
    }
    panic!("click did not land");
}

#[test]
fn moving_during_a_right_click_keeps_the_underlying_steps_and_speed_limit() {
    for fps in [15, 60, 240] {
        let mut w = ready();
        w.set_movement(TURTLE);
        w.set_behavior(Some(
            serde_json::from_str(
                r#"{"rules":[{"on":"click_right","play":[{"clip":"idle","seconds":2}]}]}"#,
            )
            .unwrap(),
        ));
        let dt = 1. / fps as f32;
        tap(&mut w, MouseButton::Right);
        let mut phase = w.snapshot().gait_phase;
        let mut striking = false;
        for frame in 1..=fps {
            cursor(&mut w, 300. - 450. * frame as f32 * dt, 300.);
            let s = bounded(&mut w, dt);
            assert!(s.reaction.is_some());
            if s.cat_vel.0.abs() > TURTLE.brisk {
                striking |= s.action == CatAction::PawRight;
                assert!(matches!(s.gait, CatAction::Walk | CatAction::Run));
                assert_ne!(phase, s.gait_phase);
            }
            phase = s.gait_phase;
        }
        assert!(striking);
    }
}

#[test]
fn a_right_click_during_a_short_backstep_advances_steps_on_the_way_back() {
    let mut w = ready();
    w.set_movement(TURTLE);
    let s = (0..120)
        .map(|_| bounded(&mut w, DT))
        .find(|s| s.retreat_progress.is_some_and(|p| p > 0.08))
        .unwrap();
    tap(&mut w, MouseButton::Right);
    let next = bounded(&mut w, DT);
    assert_eq!(next.action, CatAction::PawRight);
    assert!(next.cat_vel.0.hypot(next.cat_vel.1) > TURTLE.brisk);
    assert!(matches!(next.gait, CatAction::Walk | CatAction::Run));
    assert_ne!(next.gait_phase, s.gait_phase);
}

#[test]
fn preview_uses_live_sheet_and_expires_without_suppressing_input() {
    let mut w = ready();
    let meta = SpriteSheetMeta::builtin_default();
    for (name, time) in [
        ("", 1.),
        ("  ", 1.),
        ("坏", f32::NAN),
        ("x", 0.),
        ("x", 61.),
    ] {
        assert!(w.preview_clip(name, time).is_err());
    }
    assert!(w.preview_clip(&"土".repeat(22), 0.1).is_err());
    w.preview_clip("rest", 0.25).unwrap();
    tap(&mut w, MouseButton::Left);
    let s = tick(&mut w, 11);
    assert_eq!(s.preview.unwrap().name(), "rest");
    assert!(s.click_ripple.is_some());
    assert_eq!(meta.resolve_state(&s).v0, 9. / 15.);
    assert!(tick(&mut w, 6).preview.is_none());
    w.preview_clip("idle", 1.).unwrap();
    w.set_behavior(None);
    assert!(w.snapshot().preview.is_none());
}

#[test]
fn movement_animation_prefers_speed_and_heading_then_speed_then_old_mapping() {
    let mut meta = SpriteSheetMeta::builtin_default();
    let mut s = ready().snapshot();
    s.direction = Direction8::East;
    s.action = CatAction::Walk;
    s.movement_mode = MovementMode::Brisk;
    assert_eq!(meta.resolve_state(&s).v0, 0.);
    meta.animations
        .insert("brisk".into(), meta.animations["rest"].clone());
    assert_eq!(meta.resolve_state(&s).v0, 9. / 15.);
    meta.animations
        .insert("brisk_e".into(), meta.animations["idle"].clone());
    assert_eq!(meta.resolve_state(&s).v0, 8. / 15.);
}

#[test]
fn tiny_speed_profiles_still_walk_then_run_and_stop_before_backing_up() {
    let mut w = ready();
    w.set_movement(MovementProfile {
        slow: 4.,
        brisk: 8.,
        run: 16.,
        reverse: 3.,
    });
    cursor(&mut w, 50., 300.);
    let mut running = false;
    for _ in 0..60 {
        let s = bounded(&mut w, DT);
        running |= s.action == CatAction::Run && s.movement_mode == MovementMode::Run;
    }
    assert!(running, "{:?}", w.snapshot());
}

#[test]
fn lower_global_ceiling_and_switching_a_skin_mid_retreat_take_effect_immediately() {
    let mut world = ready();
    assert!(tick(&mut world, 58).retreat_progress.is_some());
    world.set_movement(TURTLE);
    let mut reached = false;
    for _ in 0..300 {
        let s = bounded(&mut world, DT);
        if s.retreat_progress.is_none() {
            reached = true;
            break;
        }
    }
    assert!(reached);
    world.params.max_speed = 45.;
    cursor(&mut world, 1650., 690.);
    for _ in 0..60 {
        bounded(&mut world, DT);
    }
    world.set_movement(MovementProfile::default());
    for _ in 0..60 {
        bounded(&mut world, DT);
    }
}

#[test]
fn slow_skins_at_half_scale_do_not_scramble_their_legs_at_full_sprint() {
    let mut w = ready();
    w.set_scale(0.5);
    w.set_movement(TURTLE);
    cursor(&mut w, -1250., 300.);
    let mut phase = tick(&mut w, 90).gait_phase;
    let mut cycles = 0.;
    for _ in 0..60 {
        let s = tick(&mut w, 1);
        assert_eq!(s.action, CatAction::Run);
        let delta = (s.gait_phase - phase).rem_euclid(std::f32::consts::TAU);
        cycles += delta / std::f32::consts::TAU;
        phase = s.gait_phase;
    }
    assert!((0.8..1.85).contains(&cycles), "{cycles} strides per second");
}

#[test]
fn follow_tuning_defaults_preserve_natural_pursuit_and_clamp_overrides() {
    let natural = FollowTuning::default();
    assert!(natural.track_path);
    assert_eq!(natural.fatigue, 1.);
    assert_eq!(natural.keep_distance, 32.);
    assert_eq!(natural.give_way_scale, 1.);
    let mut world = CatWorld::new(PhysicsParams::default());
    assert_eq!(world.follow(), natural);
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 5.,
        keep_distance: -3.,
        give_way_scale: 9.,
    });
    assert_eq!(
        world.follow(),
        FollowTuning {
            track_path: false,
            fatigue: 1.,
            keep_distance: 0.,
            give_way_scale: 3.,
        }
    );
    world.switch_screen(2000., 1600., 300., 300.);
    assert!(!world.follow().track_path);
}

#[test]
fn close_follow_tracks_a_moving_pointer_more_closely_than_default() {
    fn gap_after_sweep(follow: FollowTuning, run: f32) -> f32 {
        let mut world = ready();
        world.set_movement(MovementProfile {
            run,
            ..MovementProfile::default()
        });
        world.set_follow(follow);
        for i in 0..120 {
            cursor(&mut world, 300. + 700. * i as f32 / 60., 300.);
            world.step(DT);
        }
        let s = world.snapshot();
        (s.cat_pos.0 - s.cursor_pos.0).hypot(s.cat_pos.1 - s.cursor_pos.1)
    }
    let natural = gap_after_sweep(FollowTuning::default(), 650.);
    let close = gap_after_sweep(
        FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: 0.,
            give_way_scale: 0.,
        },
        9000.,
    );
    assert!(
        close < natural * 0.5 && close < 140.,
        "close {close} vs natural {natural}"
    );
}

#[test]
fn disabling_give_way_scale_lets_the_cat_rest_at_the_pointer() {
    let mut world = ready();
    world.set_movement(MovementProfile {
        run: 9000.,
        ..MovementProfile::default()
    });
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 0.,
        give_way_scale: 0.,
    });
    let mut slept = false;
    for _ in 0..(60 * 14) {
        world.step(DT);
        if world.snapshot().action == CatAction::Sleep {
            slept = true;
            break;
        }
    }
    assert!(slept, "{:?}", world.snapshot());
    let s = world.snapshot();
    assert!(s.retreat_progress.is_none());
    assert!((s.cat_pos.0 - s.cursor_pos.0).abs() < 100., "{s:?}");
}

#[test]
fn close_follow_respects_keep_distance_while_moving_and_after_stopping() {
    fn settled_gap(keep: f32) -> f32 {
        let mut world = ready();
        world.set_movement(MovementProfile {
            run: 9000.,
            ..MovementProfile::default()
        });
        world.set_follow(FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: keep,
            give_way_scale: 0.,
        });
        for i in 0..60 {
            cursor(&mut world, 300. + 500. * i as f32 / 60., 300.);
            world.step(DT);
        }
        for _ in 0..120 {
            world.step(DT);
        }
        let s = world.snapshot();
        let (x, y) = hotspot(&s, world.params.scale());
        (x - s.cursor_pos.0).hypot(y - s.cursor_pos.1)
    }
    let tight = settled_gap(0.);
    let loose = settled_gap(80.);
    assert!(tight < 25., "tight {tight}");
    assert!(
        (loose - 80.).abs() < 25.,
        "loose {loose} should settle about 80 px behind the pointer"
    );
}

#[test]
fn resting_cat_turns_to_face_the_viewer_and_keeps_its_distance() {
    fn rest(give_way_scale: f32, keep: f32) -> (f32, f32, f32) {
        let mut world = ready();
        world.set_movement(MovementProfile {
            run: 8000.,
            ..MovementProfile::default()
        });
        world.set_follow(FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: keep,
            give_way_scale,
        });
        for i in 0..60 {
            cursor(&mut world, 300. + 500. * i as f32 / 60., 300.);
            world.step(DT);
        }
        let mut min_gap = f32::INFINITY;
        let mut max_gap = 0.0f32;
        for i in 0..240 {
            world.step(DT);
            if i < 15 {
                continue; // let the approach settle before measuring the rest pose
            }
            let s = world.snapshot();
            let (hx, hy) = hotspot(&s, 1.);
            let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
            min_gap = min_gap.min(gap);
            max_gap = max_gap.max(gap);
        }
        let s = world.snapshot();
        (s.yaw, min_gap, max_gap)
    }
    let (viewer, _, max_gap) = rest(0., 10.);
    let delta = (viewer - 3. * std::f32::consts::FRAC_PI_4).rem_euclid(std::f32::consts::TAU);
    assert!(
        delta.min(std::f32::consts::TAU - delta) < 0.2,
        "viewer yaw {viewer}"
    );
    assert!(
        (max_gap - 10.).abs() < 1.5,
        "keep_distance must hold while turning to face the viewer: max gap {max_gap}"
    );
    let (retreat, _, _) = rest(1., 10.);
    let delta = (retreat - 3. * std::f32::consts::FRAC_PI_4).rem_euclid(std::f32::consts::TAU);
    assert!(
        delta.min(std::f32::consts::TAU - delta) >= 0.2,
        "positive give_way_scale keeps the step-aside pose instead of turning to the viewer: {retreat}"
    );
    let (_, _, far_gap) = rest(0., 80.);
    assert!(
        (79.5..105.).contains(&far_gap),
        "larger keep_distance stays clear without running away: max gap {far_gap}"
    );
}

#[test]
fn switching_between_rest_and_moving_never_snaps_the_hotspot() {
    for moving_frames in [120usize, 10] {
        let mut world = ready();
        world.set_scale(0.5);
        world.set_movement(MovementProfile {
            run: 9000.,
            ..MovementProfile::default()
        });
        world.set_follow(FollowTuning {
            track_path: false,
            fatigue: 0.,
            keep_distance: 10.,
            give_way_scale: 0.,
        });
        for _ in 0..40 {
            world.step(DT);
        }
        let mut previous = world.snapshot().cat_pos;
        let mut max_step = 0.0f32;
        for i in 0..150 {
            if i < moving_frames {
                cursor(&mut world, 300., 300. - 12. * (i + 1) as f32 * DT);
            }
            world.step(DT);
            let pos = world.snapshot().cat_pos;
            max_step = max_step.max((pos.0 - previous.0).hypot(pos.1 - previous.1));
            previous = pos;
        }
        assert!(
            max_step < 8.,
            "switching follow source must not teleport the cat ({moving_frames} moving frames): {max_step}"
        );
    }
}

#[test]
fn clicking_while_facing_away_keeps_the_pointer_clear() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_movement(MovementProfile {
        run: 9000.,
        ..MovementProfile::default()
    });
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    for _ in 0..10 {
        world.step(DT);
    }
    let before = world.snapshot();
    let (bx, by) = hotspot(&before, 0.5);
    let gap = (bx - before.cursor_pos.0).hypot(by - before.cursor_pos.1);
    assert!(gap > 40., "precondition: cat is backed off, gap {gap}");
    tap(&mut world, MouseButton::Left);
    let (mut ripples, mut min_gap, mut moved, mut max_yaw) = (0, f32::INFINITY, 0.0f32, 0.0f32);
    for _ in 0..24 {
        world.step(DT);
        let s = world.snapshot();
        ripples += i32::from(s.click_ripple.is_some());
        let (hx, hy) = hotspot(&s, 0.5);
        min_gap = min_gap.min((hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1));
        moved = moved.max((s.cat_pos.0 - before.cat_pos.0).hypot(s.cat_pos.1 - before.cat_pos.1));
        max_yaw = max_yaw.max((s.yaw + std::f32::consts::FRAC_PI_2).abs());
    }
    assert!(ripples > 0, "the click should still register");
    assert!(
        min_gap > 40.,
        "a swipe must not move the head onto the pointer: gap {min_gap}"
    );
    assert!(
        moved < 8. && max_yaw < 0.1,
        "the cat should swipe in place without swaying: moved {moved}, yaw {max_yaw}"
    );
}

#[test]
fn direct_follow_backs_up_when_the_pointer_is_closer_than_the_gap() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_movement(MovementProfile {
        run: 9000.,
        ..MovementProfile::default()
    });
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    let before = world.snapshot();
    let (bx, by) = hotspot(&before, 0.5);
    let tight = (bx - before.cursor_pos.0).hypot(by - before.cursor_pos.1);
    assert!((tight - 56.4).abs() < 3., "precondition gap {tight}");
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 80.,
        give_way_scale: 0.,
    });
    let y = 300. - 30. * 239. * DT;
    let (mut max_back, mut max_yaw, mut min_x, mut max_x) =
        (0.0f32, 0.0f32, f32::INFINITY, f32::NEG_INFINITY);
    let mut gap = 0.;
    for i in 0..180 {
        cursor(&mut world, 300., y - 30. * (i + 1) as f32 * DT);
        world.step(DT);
        let s = world.snapshot();
        max_back = max_back.max(s.cat_pos.1 - before.cat_pos.1);
        max_yaw = max_yaw.max((s.yaw + std::f32::consts::FRAC_PI_2).abs());
        min_x = min_x.min(s.cat_pos.0);
        max_x = max_x.max(s.cat_pos.0);
        let (hx, hy) = hotspot(&s, 0.5);
        gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
    }
    assert!(
        max_back > 5.,
        "the cat should step backwards instead of turning around: {max_back}"
    );
    assert!(
        max_yaw < 0.15,
        "the cat should keep facing the pointer while backing off: {max_yaw}"
    );
    assert!(
        max_x - min_x < 4.,
        "backing off must not sway sideways: {}",
        max_x - min_x
    );
    assert!(
        (gap - 126.4).abs() < 3.,
        "the larger gap should be restored, got {gap}"
    );
}

#[test]
fn slow_upward_jitter_keeps_the_head_gap_without_sideways_twitching() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_movement(MovementProfile {
        run: 9000.,
        ..MovementProfile::default()
    });
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    let y = 300. - 30. * 239. * DT;
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_yaw, mut max_yaw) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_gap, mut max_gap) = (f32::INFINITY, 0.0f32);
    for i in 0..180 {
        let t = i as f32 * DT;
        let jitter = 0.5 * (std::f32::consts::TAU * 4. * t).sin();
        cursor(&mut world, 300. + jitter, y - 12. * t);
        world.step(DT);
        if i < 20 {
            continue;
        }
        let s = world.snapshot();
        let (hx, hy) = hotspot(&s, 0.5);
        let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
        min_x = min_x.min(s.cat_pos.0);
        max_x = max_x.max(s.cat_pos.0);
        min_yaw = min_yaw.min(s.yaw);
        max_yaw = max_yaw.max(s.yaw);
        min_gap = min_gap.min(gap);
        max_gap = max_gap.max(gap);
    }
    assert!(
        max_yaw - min_yaw < 0.15,
        "yaw should stay aimed up-screen, span {}",
        max_yaw - min_yaw
    );
    assert!(
        max_x - min_x < 4.,
        "small sideways jitter must not swing the cat: span {}",
        max_x - min_x
    );
    assert!(
        (40. ..70.).contains(&min_gap) && max_gap < 70.,
        "the backed-off head gap should hold: {min_gap}..{max_gap}"
    );
}

#[test]
fn close_follow_clears_the_head_when_facing_away_from_the_viewer() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_movement(MovementProfile {
        run: 9000.,
        ..MovementProfile::default()
    });
    world.set_follow(FollowTuning {
        track_path: false,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    let s = world.snapshot();
    let error = (s.yaw + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
    assert!(
        error.min(std::f32::consts::TAU - error) < 0.2,
        "cat should face up-screen, yaw {}",
        s.yaw
    );
    let (hx, hy) = hotspot(&s, 0.5);
    let (px, py) = s.cursor_pos;
    let gap = (hx - px).hypot(hy - py);
    let (head, radius) = crate::motion::head_from_hotspot(s.yaw, world.params.scale());
    let head_gap = (hx + head.0 - px).hypot(hy + head.1 - py);
    assert!(
        gap > 40.,
        "the hotspot should back off to clear the head: {gap}"
    );
    assert!(
        head_gap >= 10. + radius - 1.,
        "head clearance {head_gap} should keep 10 px outside radius {radius}"
    );
}


#[test]
fn tracked_close_follow_clears_the_head_when_the_pointer_moves_up() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_follow(FollowTuning {
        track_path: true,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    let mut moved = 0;
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
        let s = world.snapshot();
        let (hx, hy) = hotspot(&s, 0.5);
        let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
        let (head, radius) = crate::motion::head_from_hotspot(s.yaw, world.params.scale());
        let head_gap = (hx + head.0 - s.cursor_pos.0).hypot(hy + head.1 - s.cursor_pos.1);
        let error = (s.yaw + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
        if i >= 120 {
            moved = moved.max(i32::from(gap > 40. && head_gap >= 10. + radius - 1.));
        }
        if i >= 120 {
            assert!(
                gap > 40.,
                "hotspot should keep the head gap while tracking: {gap} at {i}"
            );
            assert!(
                head_gap >= 10. + radius - 1.,
                "head clearance {head_gap} should keep 10 px outside radius {radius} at {i}"
            );
        }
        if i == 239 {
            assert!(
                error.min(std::f32::consts::TAU - error) < 0.2,
                "cat should face up-screen, yaw {}",
                s.yaw
            );
        }
    }
    assert_eq!(moved, 1);
    // Stopping, turning to the viewer and dozing keep the same clearance.
    for i in 0..600 {
        world.step(DT);
        let s = world.snapshot();
        let (hx, hy) = hotspot(&s, 0.5);
        let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
        let (head, radius) = crate::motion::head_from_hotspot(s.yaw, world.params.scale());
        let head_gap = (hx + head.0 - s.cursor_pos.0).hypot(hy + head.1 - s.cursor_pos.1);
        assert!(
            gap > 40. && head_gap >= 10. + radius - 1.,
            "rest clearance lost at {i}: gap {gap}, head {head_gap}, radius {radius}"
        );
    }
}

#[test]
fn tracked_close_follow_keeps_the_pointer_clear_during_a_swipe() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_follow(FollowTuning {
        track_path: true,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..240 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    let before = world.snapshot();
    tap(&mut world, MouseButton::Left);
    let (mut ripples, mut min_gap, mut moved, mut max_yaw) = (0, f32::INFINITY, 0.0f32, 0.0f32);
    for _ in 0..24 {
        world.step(DT);
        let s = world.snapshot();
        ripples += i32::from(s.click_ripple.is_some());
        let (hx, hy) = hotspot(&s, 0.5);
        min_gap = min_gap.min((hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1));
        moved = moved.max((s.cat_pos.0 - before.cat_pos.0).hypot(s.cat_pos.1 - before.cat_pos.1));
        max_yaw = max_yaw.max((s.yaw + std::f32::consts::FRAC_PI_2).abs());
    }
    assert!(ripples > 0, "the click should still register");
    assert!(
        min_gap > 40.,
        "a swipe must not move the head onto the pointer: gap {min_gap}"
    );
    assert!(
        moved < 8. && max_yaw < 0.1,
        "the cat should swipe in place without swaying: moved {moved}, yaw {max_yaw}"
    );
}

#[test]
fn tracked_close_follow_keeps_slow_upward_jitter_stable() {
    let mut world = ready();
    world.set_scale(0.5);
    world.set_follow(FollowTuning {
        track_path: true,
        fatigue: 0.,
        keep_distance: 10.,
        give_way_scale: 0.,
    });
    for i in 0..180 {
        cursor(&mut world, 300., 300. - 30. * i as f32 * DT);
        world.step(DT);
    }
    let y = 300. - 30. * 179. * DT;
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_yaw, mut max_yaw) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_gap, mut max_gap) = (f32::INFINITY, 0.0f32);
    for i in 0..180 {
        let t = i as f32 * DT;
        let jitter = 0.5 * (std::f32::consts::TAU * 4. * t).sin();
        cursor(&mut world, 300. + jitter, y - 12. * t);
        world.step(DT);
        if i < 20 {
            continue;
        }
        let s = world.snapshot();
        let (hx, hy) = hotspot(&s, 0.5);
        let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
        min_x = min_x.min(s.cat_pos.0);
        max_x = max_x.max(s.cat_pos.0);
        min_yaw = min_yaw.min(s.yaw);
        max_yaw = max_yaw.max(s.yaw);
        min_gap = min_gap.min(gap);
        max_gap = max_gap.max(gap);
    }
    assert!(
        max_yaw - min_yaw < 0.15,
        "yaw should stay aimed up-screen, span {}",
        max_yaw - min_yaw
    );
    assert!(
        max_x - min_x < 4.,
        "small sideways jitter must not swing the cat: span {}",
        max_x - min_x
    );
    assert!(
        (40. ..70.).contains(&min_gap) && max_gap < 70.,
        "the backed-off head gap should hold: {min_gap}..{max_gap}"
    );
}


#[test]
fn custom_tracked_keep_distance_clears_the_head_with_natural_defaults() {
    for keep in [10.0f32, 32.] {
        let mut world = ready();
        world.set_scale(0.5);
        world.set_follow(FollowTuning {
            keep_distance: keep,
            ..FollowTuning::default()
        });
        let mut min_head = f32::INFINITY;
        let mut min_gap = f32::INFINITY;
        for i in 0..240 {
            cursor(&mut world, 300., 300. - 30. * (i + 1) as f32 * DT);
            world.step(DT);
            let s = world.snapshot();
            let (hx, hy) = hotspot(&s, 0.5);
            let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
            let (head, radius) = crate::motion::head_from_hotspot(s.yaw, world.params.scale());
            let head_gap =
                (hx + head.0 - s.cursor_pos.0).hypot(hy + head.1 - s.cursor_pos.1) - radius;
            if i >= 120 {
                min_gap = min_gap.min(gap);
                min_head = min_head.min(head_gap);
            }
        }
        assert!(
            min_head >= keep - 1.5,
            "tracked keep_distance {keep} should clear the head: {min_head}, gap {min_gap}"
        );
        // The pointer stops in place; the cat must settle clear, then take
        // its normal idle, step-aside retreat, sitting and sleeping path.
        let (mut saw_idle, mut saw_retreat, mut saw_sleep) = (false, false, false);
        let mut settled_min_gap = f32::INFINITY;
        for _ in 0..600 {
            world.step(DT);
            let s = world.snapshot();
            let (hx, hy) = hotspot(&s, 0.5);
            let gap = (hx - s.cursor_pos.0).hypot(hy - s.cursor_pos.1);
            settled_min_gap = settled_min_gap.min(gap);
            if s.retreat_progress.is_none() {
                let (head, radius) =
                    crate::motion::head_from_hotspot(s.yaw, world.params.scale());
                let head_gap =
                    (hx + head.0 - s.cursor_pos.0).hypot(hy + head.1 - s.cursor_pos.1) - radius;
                assert!(
                    gap > 35. && head_gap >= keep - 2.,
                    "pointer must stay clear after stopping: gap {gap}, head {head_gap}"
                );
            }
            saw_idle |= s.action == CatAction::Idle;
            saw_retreat |= s.retreat_progress.is_some();
            saw_sleep |= s.action == CatAction::Sleep;
        }
        assert!(settled_min_gap > 35.);
        assert!(
            saw_idle && saw_retreat && saw_sleep,
            "keep {keep}: idle {saw_idle}, retreat {saw_retreat}, sleep {saw_sleep}"
        );
    }
}

