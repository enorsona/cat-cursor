use super::*;

const DT: f32 = 1. / 60.;
fn cursor(world: &mut CatWorld, x: f32, y: f32) {
    world.push_input(GlobalInput::PointerMove { x, y });
}
fn tight() -> FollowTuning {
    FollowTuning {
        keep_distance: 0.,
        ..FollowTuning::default()
    }
}
fn ready() -> CatWorld {
    let mut world = CatWorld::new(PhysicsParams::default());
    world.set_follow(tight());
    cursor(&mut world, 300., 300.);
    world
}
fn tick(world: &mut CatWorld, frames: i32) -> RenderState {
    for _ in 0..frames {
        world.step(DT);
    }
    world.snapshot()
}
fn tap(world: &mut CatWorld, button: MouseButton) {
    world.push_input(GlobalInput::MouseDown(button));
    world.push_input(GlobalInput::MouseUp(button));
}
fn hotspot(s: &RenderState, scale: f32) -> (f32, f32) {
    let len = PAW_REACH * MODEL_SCALE * scale;
    (
        s.cat_pos.0 + len * s.yaw.cos(),
        s.cat_pos.1 + len * s.yaw.sin() * ELEV_SIN,
    )
}

fn assert_clear_at_rest(s: &RenderState, scale: f32) {
    let (x, y) = s.cursor_pos;
    assert!(
        matches!(
            s.action,
            CatAction::Sit | CatAction::LieDown | CatAction::Sleep
        ),
        "{s:?}"
    );
    let dx = (s.cat_pos.0 - x).abs();
    assert!(dx > 40. + 45. * scale && dx < 110. + 86. * scale, "{s:?}");
    assert!((s.cat_pos.1 - y).abs() < 40. * scale + 20., "{s:?}");
    assert!((x - s.cat_pos.0) * s.yaw.cos() > 0., "{s:?}");
}

#[test]
fn new_world_starts_with_shaoye_and_preserves_an_explicit_black_coat() {
    let mut world = ready();
    assert_eq!(world.snapshot().coat, CatCoat::MaineCoon);
    world.coat = CatCoat::from_name(" Black ");
    assert_eq!(tick(&mut world, 1).coat, CatCoat::Black);
}

#[test]
fn maine_coon_config_aliases_round_trip_to_one_menu_entry() {
    for alias in ["maine_coon", "mainecoon", "maine-coon"] {
        let coat = CatCoat::from_name(alias);
        assert_eq!(coat.id(), "maine_coon");
        assert_eq!(coat.display_name(), "缅因猫（少爷）");
        let input = serde_json::json!(alias);
        assert_eq!(serde_json::from_value::<CatCoat>(input).unwrap(), coat);
        assert_eq!(serde_json::to_value(coat).unwrap(), "maine_coon");
    }
    let mut world = ready();
    let mut ids = std::collections::HashSet::new();
    for coat in CatCoat::ALL {
        assert!(ids.insert(coat.id()));
        world.coat = CatCoat::from_name(coat.id());
        assert_eq!(tick(&mut world, 1).coat, coat);
    }
    assert!(ids.contains("maine_coon"));
    assert_eq!(ids.len(), 7);
}

#[test]
fn projected_paw_reaches_the_cursor_and_respects_user_scale_and_offset() {
    for (scale, offset) in [(1., (0., 0.)), (0.5, (30., 30.)), (2., (-10., 5.))] {
        let mut world = CatWorld::new(PhysicsParams {
            cat_scale: scale,
            anchor_offset: offset,
            ..Default::default()
        });
        world.set_follow(tight());
        cursor(&mut world, 100., 200.);
        let s = world.snapshot();
        assert!(s.has_cursor);
        assert_eq!(s.cursor_pos, (100., 200.));
        let (x, y) = hotspot(&s, scale);
        assert!((x - 100. - offset.0).hypot(y - 200. - offset.1) < 0.01);
        cursor(&mut world, 500., 400.);
        assert_eq!(world.snapshot().cursor_pos, (500., 400.));
        assert_eq!(world.snapshot().cat_pos, s.cat_pos);
        let settled = tick(&mut world, 240);
        assert_clear_at_rest(&settled, scale);
        tap(&mut world, MouseButton::Left);
        // Large skins can start farther from the target than the wind-up
        // permits. Wait for the approach, then verify the actual impact.
        let contact = (0..60)
            .map(|_| tick(&mut world, 1))
            .find(|s| s.click_ripple.is_some())
            .expect("click did not land");
        assert_eq!(contact.click_ripple, Some(((500., 400.), 0.)));
        let (x, y) = hotspot(&contact, scale);
        assert!(
            (x - 500. - offset.0).hypot(y - 400. - offset.1) < 0.8,
            "{settled:?}"
        );
    }
}

#[test]
fn direction8_quantization_covers_all_eight_sectors() {
    assert_eq!(Direction8::from_velocity(10.0, 0.0), Direction8::East);
    assert_eq!(Direction8::from_velocity(10.0, 10.0), Direction8::SouthEast);
    assert_eq!(Direction8::from_velocity(0.0, 10.0), Direction8::South);
    assert_eq!(
        Direction8::from_velocity(-10.0, 10.0),
        Direction8::SouthWest
    );
    assert_eq!(Direction8::from_velocity(-10.0, 0.0), Direction8::West);
    assert_eq!(
        Direction8::from_velocity(-10.0, -10.0),
        Direction8::NorthWest
    );
    assert_eq!(Direction8::from_velocity(0.0, -10.0), Direction8::North);
    assert_eq!(
        Direction8::from_velocity(10.0, -10.0),
        Direction8::NorthEast
    );
}

// Measured with the reference controller at 60 Hz. Frames count from
// pointer-down; releasing the button must not abort a strike.
#[test]
fn paw_impacts_and_recovery_keep_reference_timing() {
    for (button, action, hit, end) in [
        (MouseButton::Left, CatAction::PawLeft, 11, 23),
        (MouseButton::Right, CatAction::PawRight, 11, 23),
        (MouseButton::Middle, CatAction::PawBoth, 13, 28),
    ] {
        let mut world = ready();
        let yaw = world.snapshot().yaw;
        tap(&mut world, button);
        assert_eq!(world.snapshot().yaw, yaw);
        let before = tick(&mut world, hit - 1);
        assert_eq!(before.action, action);
        assert_eq!(before.click_ripple, None);
        let contact = tick(&mut world, 1);
        assert_eq!(contact.click_ripple, Some(((300., 300.), 0.)));
        let side = match button {
            MouseButton::Left => 5.,
            MouseButton::Right => -5.,
            MouseButton::Middle => 0.,
        };
        assert!((contact.paw_offset.0 + side).abs() < 0.01);
        assert_eq!(tick(&mut world, end - hit - 1).action, action);
        assert_eq!(tick(&mut world, 1).action, CatAction::Idle);
        assert_eq!(tick(&mut world, 30).click_ripple, None);
    }
}

#[test]
fn chained_clicks_strike_in_order_and_keep_overlapping_ripples() {
    let mut world = ready();
    for button in [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Right,
        MouseButton::Middle,
    ] {
        tap(&mut world, button);
    }
    let mut hits = vec![];
    for i in 1..=38 {
        let state = tick(&mut world, 1);
        if state.click_ripple.is_some_and(|(_, age)| age == 0.) {
            hits.push((i, state.action));
        }
        if i == 23 {
            assert_eq!(state.ripples.iter().flatten().count(), 3);
            assert_eq!(state.ripples[0].unwrap().2, 1.4);
            assert_eq!(state.ripples[1].unwrap().2, 1.);
        }
    }
    assert_eq!(
        hits,
        vec![
            (6, CatAction::PawLeft),
            (12, CatAction::PawRight),
            (23, CatAction::PawBoth)
        ]
    );
    assert_eq!(world.snapshot().action, CatAction::Idle);
}

#[test]
fn dashed_click_is_delayed_until_paw_can_reach_its_target() {
    let mut world = ready();
    tick(&mut world, 6);
    cursor(&mut world, 800., 300.);
    tap(&mut world, MouseButton::Left);
    let mut start = None;
    let mut hit = None;
    for i in 1..=90 {
        let state = tick(&mut world, 1);
        if state.action == CatAction::PawLeft {
            start.get_or_insert(i);
        }
        if state.click_ripple.is_some() {
            hit.get_or_insert(i);
            let (x, y) = hotspot(&state, 1.);
            assert!((x - 800.).hypot(y - 300.) < 10.);
        }
    }
    let earliest =
        ((800. - 300. - 2. * PAW_REACH * MODEL_SCALE) / world.movement().run / DT).ceil() as i32;
    let hit = hit.unwrap();
    assert!(
        (earliest..=earliest + 24).contains(&hit),
        "hit at {hit}, earliest {earliest}"
    );
    assert_eq!(hit - start.unwrap(), 10);
}

#[test]
fn scroll_direction_and_rate_and_finish() {
    let meta = SpriteSheetMeta::builtin_default();
    for (dx, dy, sign, frames) in [(0., 48., -1., 30), (0., -48., 1., 26), (48., 1., 1., 26)] {
        let mut world = ready();
        world.push_input(GlobalInput::Scroll {
            delta_x: dx,
            delta_y: dy,
        });
        let rolling = tick(&mut world, 6);
        assert_eq!(rolling.action, CatAction::Roll);
        assert_eq!(rolling.roll_angle.signum(), sign);
        assert_eq!(meta.resolve_state(&rolling).u0 >= 0.5, sign > 0.);
        assert_eq!(tick(&mut world, frames - 7).action, CatAction::Roll);
        assert_eq!(tick(&mut world, 1).action, CatAction::Idle);
    }
}

#[test]
fn click_interrupts_sleep_and_roll_while_scroll_does_not_cut_a_paw_short() {
    let mut world = ready();
    assert_eq!(tick(&mut world, 240).action, CatAction::Sleep);
    tap(&mut world, MouseButton::Middle);
    assert_eq!(tick(&mut world, 1).action, CatAction::PawBoth);
    let wheel = GlobalInput::Scroll {
        delta_x: 0.,
        delta_y: 48.,
    };
    world.push_input(wheel);
    assert_eq!(tick(&mut world, 12).action, CatAction::PawBoth);
    tick(&mut world, 20);
    world.push_input(wheel);
    assert_eq!(tick(&mut world, 3).action, CatAction::Roll);
    tap(&mut world, MouseButton::Right);
    assert_eq!(tick(&mut world, 11).action, CatAction::PawRight);
    assert_eq!(tick(&mut world, 20).action, CatAction::Idle);
}

#[test]
fn dragging_grips_until_release_and_tray_previews_recover() {
    let mut world = ready();
    world.push_input(GlobalInput::MouseDown(MouseButton::Left));
    cursor(&mut world, 305., 300.);
    assert_eq!(tick(&mut world, 1).action, CatAction::PawLeft);
    cursor(&mut world, 315., 300.);
    assert_eq!(tick(&mut world, 120).action, CatAction::Stretch);
    world.push_input(GlobalInput::MouseUp(MouseButton::Left));
    assert_eq!(tick(&mut world, 1).action, CatAction::Idle);
    world.push_input(GlobalInput::Meow);
    assert_eq!(tick(&mut world, 60).action, CatAction::Meow);
    assert_eq!(tick(&mut world, 10).action, CatAction::Idle);
    world.push_input(GlobalInput::Loading(true));
    assert_eq!(tick(&mut world, 180).action, CatAction::Loading);
    assert_eq!(tick(&mut world, 15).action, CatAction::Sit);
}

#[test]
fn default_idle_chain_and_two_wake_speeds() {
    let mut world = ready();
    assert_eq!(tick(&mut world, 59).action, CatAction::Walk);
    assert_eq!(tick(&mut world, 60).action, CatAction::Sit);
    assert_eq!(tick(&mut world, 12).action, CatAction::Sit);
    let lying = tick(&mut world, 2);
    assert_eq!(lying.action, CatAction::LieDown);
    assert!((lying.action_progress - 0.2775).abs() < 0.01);
    assert_eq!(tick(&mut world, 93).action, CatAction::Sleep);
    cursor(&mut world, 304., 300.);
    assert_eq!(tick(&mut world, 4).action, CatAction::Sleep);
    let mut fast = world.clone();
    cursor(&mut world, 306., 300.);
    assert_eq!(tick(&mut world, 165).action, CatAction::WakeUp);
    assert_eq!(tick(&mut world, 5).action, CatAction::Idle);
    cursor(&mut fast, 380., 300.);
    let wake = tick(&mut fast, 9);
    assert_eq!(wake.action, CatAction::WakeUp);
    assert!(wake.lift > 8.);
    assert_ne!(tick(&mut fast, 7).action, CatAction::WakeUp);
}

#[test]
fn hard_shake_triggers_spinfall_and_gentle_shake_triggers_purr() {
    let mut world = CatWorld::new(PhysicsParams::default());
    world.push_input(GlobalInput::PointerMove { x: 300.0, y: 300.0 });
    for i in 0..7 {
        let x = if i % 2 == 0 { 440.0 } else { 200.0 };
        world.push_input(GlobalInput::PointerMove { x, y: 300.0 });
        world.step(0.04);
    }
    assert_eq!(world.snapshot().action, CatAction::SpinFall);

    // 轻柔慢摇触发 Purr360
    let mut gentle = CatWorld::new(PhysicsParams::default());
    gentle.push_input(GlobalInput::PointerMove { x: 300.0, y: 300.0 });
    for i in 0..7 {
        let x = if i % 2 == 0 { 360.0 } else { 260.0 };
        gentle.push_input(GlobalInput::PointerMove { x, y: 300.0 });
        for _ in 0..14 {
            gentle.step(1.0 / 60.0);
        }
    }
    assert_eq!(gentle.snapshot().action, CatAction::Purr360);
}

#[test]
fn idle_progresses_sit_liedown_sleep_and_wakes_up() {
    let params = PhysicsParams {
        sit_after_secs: 0.5,
        idle_sleep_secs: 1.2,
        ..Default::default()
    };
    let mut world = CatWorld::new(params);
    world.push_input(GlobalInput::PointerMove { x: 50.0, y: 50.0 });

    // A short sit timer must not accelerate or cut off a backstep.
    assert_eq!(tick(&mut world, 45).action, CatAction::Walk);
    assert_eq!(tick(&mut world, 66).action, CatAction::Sit);

    for _ in 0..120 {
        world.step(1.0 / 60.0);
    }
    assert_eq!(world.snapshot().action, CatAction::Sleep);

    world.push_input(GlobalInput::PointerMove { x: 90.0, y: 50.0 });
    assert_eq!(world.snapshot().action, CatAction::WakeUp);
}

#[test]
fn smart_dot_fades_in_when_cat_lags_and_fades_out_when_settled() {
    let mut world = CatWorld::new(PhysicsParams::default());
    world.dot_mode = DotMode::Smart;
    world.push_input(GlobalInput::PointerMove { x: 100.0, y: 100.0 });
    world.step(1.0 / 60.0);
    assert_eq!(world.snapshot().dot_alpha, 0.0);

    world.push_input(GlobalInput::PointerMove { x: 600.0, y: 100.0 });
    for _ in 0..5 {
        world.step(1.0 / 60.0);
    }
    assert!(world.snapshot().dot_alpha > 0.3);

    for _ in 0..240 {
        world.step(1.0 / 60.0);
    }
    assert!(world.snapshot().dot_alpha < 0.05);
}

#[test]
fn sprite_sheet_uv_and_serde_roundtrip() {
    let meta = SpriteSheetMeta::builtin_default();
    let uv = meta.resolve_frame(CatAction::Walk, Direction8::NorthWest, 0.25);
    assert!(uv.u0 >= 0.0 && uv.u1 <= 1.0 && uv.u1 > uv.u0);
    assert!(uv.v0 >= 0.0 && uv.v1 <= 1.0 && uv.v1 > uv.v0);

    let toml_text = toml::to_string(&meta).unwrap();
    let from_toml = SpriteSheetMeta::from_toml_str(&toml_text).unwrap();
    assert_eq!(from_toml.frame_width, 64);

    let json_text = serde_json::to_string(&meta).unwrap();
    let from_json = SpriteSheetMeta::from_json_str(&json_text).unwrap();
    assert_eq!(from_json.sheet_height, 960);
}

#[test]
fn taps_and_rest_keep_wall_clock_time_at_supported_frame_rates() {
    for fps in [15, 30, 60, 120, 240] {
        let mut world = ready();
        tap(&mut world, MouseButton::Left);
        let dt = 1. / fps as f32;
        let mut hit = None;
        for i in 1..=fps {
            world.step(dt);
            let s = world.snapshot();
            if s.click_ripple.is_some() {
                hit.get_or_insert(i as f32 * dt);
            }
        }
        let contact = hit.unwrap();
        assert!((contact - 0.168).abs() <= dt, "fps={fps}, hit={contact}");
        // A stationary click is followed by a backwards walk before sitting.
        assert_eq!(world.snapshot().action, CatAction::Walk);
        for _ in 0..fps * 4 {
            world.step(dt);
        }
        assert_eq!(world.snapshot().action, CatAction::Sleep);
    }
}

#[test]
fn natural_shakes_center_the_cat_and_hard_tumbles_ignore_clicks() {
    for (frames, half_period, amplitude, action) in [
        (27, 7., 100., CatAction::SpinFall),
        (67, 24., 25., CatAction::Purr360),
    ] {
        let mut world = ready();
        world.step(DT);
        for frame in 1..=frames {
            let x = 300. + amplitude * (frame as f32 / half_period * std::f32::consts::PI).sin();
            cursor(&mut world, x, 300.);
            world.step(DT);
            if frame < frames {
                assert_ne!(world.snapshot().action, action);
            }
        }
        let start = world.snapshot();
        assert_eq!(start.action, action);
        if action == CatAction::SpinFall {
            tap(&mut world, MouseButton::Left);
            cursor(&mut world, 600., 600.);
            let fall = tick(&mut world, 120);
            assert_eq!(fall.action, CatAction::SpinFall);
            assert_eq!(fall.cat_pos, start.cat_pos);
            assert!(fall.click_ripple.is_none());
        } else {
            let purr = tick(&mut world, 24);
            let (x, y) = hotspot(&purr, 1.);
            assert!((x - 300.).hypot(y - 300.) < 15.);
            cursor(&mut world, 700., 300.);
            let mut previous = purr.cat_pos;
            for _ in 0..10 {
                let s = tick(&mut world, 1);
                assert!(
                    (s.cat_pos.0 - previous.0).hypot(s.cat_pos.1 - previous.1) < 18.,
                    "jump after purr"
                );
                previous = s.cat_pos;
            }
            assert_ne!(world.snapshot().action, CatAction::Purr360);
            assert!(tick(&mut world, 60).cat_pos.0 > 550.);
        }
    }
}

#[test]
fn roll_reverses_on_new_input_and_survives_until_the_wheel_is_quiet() {
    let mut world = ready();
    let wheel = |dy| GlobalInput::Scroll {
        delta_x: 0.,
        delta_y: dy,
    };
    for _ in 0..24 {
        world.push_input(wheel(24.));
        assert_eq!(tick(&mut world, 4).action, CatAction::Roll);
    }
    let before = world.snapshot();
    assert!(before.roll_angle < -6.);
    for _ in 0..12 {
        world.push_input(wheel(-48.));
        tick(&mut world, 4);
    }
    let after = world.snapshot();
    assert!(after.roll_angle > before.roll_angle);
    assert!(after.anim_time > before.anim_time);
    assert_eq!(tick(&mut world, 40).action, CatAction::Idle);
}

#[test]
fn reversing_direction_keeps_the_front_paw_on_the_hit_target() {
    let mut world = ready();
    world.step(DT);
    tap(&mut world, MouseButton::Left);
    for frame in 1..=36 {
        cursor(&mut world, 300. + 3. * frame as f32, 300.);
        let state = tick(&mut world, 1);
        if frame == 11 {
            assert_eq!(state.click_ripple, Some(((333., 300.), 0.)));
        }
        if frame == 24 {
            assert_eq!(state.action, CatAction::Walk);
            assert_eq!(state.click_ripple.unwrap().0, (333., 300.));
            assert!((state.cat_pos.0 - 327.).hypot(state.cat_pos.1 - 291.) < 2.);
            assert!(state.stride_scale >= 1.);
        }
    }
    let settled = tick(&mut world, 120);
    assert_eq!(settled.action, CatAction::Sit);
    assert_clear_at_rest(&settled, 1.);
}

fn change_screen(world: &mut CatWorld, x: f32, y: f32) {
    world.switch_screen(1024., 768., x, y);
}

#[test]
fn crossing_screens_drops_stale_impacts_and_keeps_clock_and_style() {
    let mut world = ready();
    world.coat = CatCoat::Calico;
    world.dot_mode = DotMode::Smart;
    world.show_cat = false;
    world.params.anchor_offset = (7., -9.);
    tap(&mut world, MouseButton::Middle);
    assert!(tick(&mut world, 14).click_ripple.is_some());
    tap(&mut world, MouseButton::Right);
    world.push_input(GlobalInput::Scroll {
        delta_x: 0.,
        delta_y: -48.,
    });
    let old = world.snapshot();
    change_screen(&mut world, 840., 600.);
    let s = world.snapshot();
    assert_eq!(s.total_time, old.total_time);
    assert_eq!(s.coat, CatCoat::Calico);
    assert_eq!(s.dot_mode, DotMode::Smart);
    assert!(!s.show_cat);
    assert_eq!(s.cursor_pos, (840., 600.));
    assert_eq!(s.cat_vel, (0., 0.));
    assert_eq!(s.action, CatAction::Idle);
    assert!(s.ripples.iter().all(Option::is_none));
    let (x, y) = hotspot(&s, 1.);
    assert!((x - 847.).hypot(y - 591.) < 0.01);
    for _ in 0..30 {
        let next = tick(&mut world, 1);
        assert!(matches!(next.action, CatAction::Idle | CatAction::Walk));
        assert_eq!(next.cursor_pos, (840., 600.));
        assert_eq!(next.action, next.gait);
        assert!(!next.show_dot);
        assert!(next.click_ripple.is_none());
    }
}

#[test]
fn crossing_screens_cancels_tumble_and_roll_without_delaying_new_taps() {
    let mut spin = ready();
    for i in 0..7 {
        cursor(&mut spin, if i % 2 == 0 { 440. } else { 200. }, 300.);
        spin.step(0.04);
    }
    assert_eq!(spin.snapshot().action, CatAction::SpinFall);
    let mut roll = ready();
    roll.push_input(GlobalInput::Scroll {
        delta_x: 0.,
        delta_y: -48.,
    });
    assert_eq!(tick(&mut roll, 4).action, CatAction::Roll);
    for mut world in [spin, roll] {
        change_screen(&mut world, 960., 550.);
        assert_eq!(world.snapshot().action, CatAction::Idle);
        tap(&mut world, MouseButton::Right);
        let contact = tick(&mut world, 11);
        assert_eq!(contact.click_ripple, Some(((960., 550.), 0.)));
        assert_eq!(contact.roll_angle, 0.);
    }
}

#[test]
fn crossing_screens_preserves_left_drag_until_release() {
    let mut world = ready();
    world.push_input(GlobalInput::MouseDown(MouseButton::Left));
    cursor(&mut world, 330., 300.);
    assert_eq!(tick(&mut world, 12).action, CatAction::Stretch);
    change_screen(&mut world, 100., 540.);
    let s = world.snapshot();
    assert_eq!(s.action, CatAction::Stretch);
    assert_eq!(s.cat_vel, (0., 0.));
    let (x, y) = hotspot(&s, 1.);
    assert!((x - 100.).hypot(y - 540.) < 0.01);
    assert_eq!(tick(&mut world, 12).action, CatAction::Stretch);
    world.push_input(GlobalInput::MouseUp(MouseButton::Left));
    assert_eq!(tick(&mut world, 1).action, CatAction::Idle);
    cursor(&mut world, 150., 540.);
    assert_ne!(tick(&mut world, 1).action, CatAction::Stretch);
}

#[test]
fn rescaling_a_sleeping_cat_keeps_hover_clear_and_does_not_wake_it() {
    let mut world = ready();
    assert_eq!(tick(&mut world, 240).action, CatAction::Sleep);
    for scale in [0.5, 2., 1.] {
        world.params.cat_scale = scale;
        let s = tick(&mut world, 1);
        assert_eq!(s.action, CatAction::Sleep);
        assert_eq!(s.cat_vel, (0., 0.));
        assert_clear_at_rest(&s, scale);
    }
}

#[test]
fn rest_heading_puts_the_body_inside_the_active_display() {
    for (x, y) in [(1., 420.), (1023., 420.), (510., 1.)] {
        let mut world = ready();
        change_screen(&mut world, x, y);
        let state = tick(&mut world, 180);
        assert!((20.0..1004.).contains(&state.cat_pos.0), "{state:?}");
        assert!(state.cat_pos.1 > 12., "{state:?}");
        assert_clear_at_rest(&state, 1.);
    }
}

#[test]
fn entering_at_a_screen_edge_starts_facing_that_edge() {
    for &(x, y) in &[(1., 420.), (1023., 420.), (510., 1.)] {
        let mut world = CatWorld::new(PhysicsParams::default());
        change_screen(&mut world, x, y);
        let s = world.snapshot();
        assert!((20.0..1004.).contains(&s.cat_pos.0), "{s:?}");
        assert!(s.cat_pos.1 > 12., "{s:?}");
        let (px, py) = hotspot(&s, 1.);
        assert!((px - x).hypot(py - y) < 0.01);
    }
}

#[test]
fn immediately_rescaling_a_stationary_cat_keeps_the_next_tap_aligned() {
    let mut world = ready();
    world.set_scale(2.);
    let s = world.snapshot();
    let (x, y) = hotspot(&s, 2.);
    assert!((x - 300.).hypot(y - 300.) < 0.01);
    tap(&mut world, MouseButton::Right);
    let strike = tick(&mut world, 11);
    assert_eq!(strike.gait, CatAction::Idle);
    assert!(strike.paw_offset.1.abs() < 0.1);
}

#[test]
fn walking_along_edges_preserves_sight_of_the_body() {
    for &(x0, y0, dx, dy) in &[
        (300., 1., 2., 0.),
        (1., 300., 0., 2.),
        (1023., 300., 0., 2.),
    ] {
        let mut world = CatWorld::new(PhysicsParams::default());
        change_screen(&mut world, x0, y0);
        for i in 1..=90 {
            cursor(&mut world, x0 + dx * i as f32, y0 + dy * i as f32);
            world.step(DT);
        }
        let s = world.snapshot();
        assert!(
            (8.0..1016.).contains(&s.cat_pos.0) && s.cat_pos.1 > 5.,
            "{s:?}"
        );
        assert!(matches!(s.action, CatAction::Walk | CatAction::Run));
    }
}

#[test]
fn top_corners_settle_without_a_perpetual_turn() {
    for scale in [0.5, 1., 2.] {
        for (x, y) in [
            (1018., 9.),
            (1009., 6.),
            (1015., 18.),
            (990., 15.),
            (6., 9.),
            (15., 6.),
            (9., 18.),
        ] {
            let mut world = CatWorld::new(PhysicsParams {
                cat_scale: scale,
                ..Default::default()
            });
            world.set_follow(tight());
            change_screen(&mut world, x, y);
            let state = tick(&mut world, 340);
            assert_eq!(state.action, CatAction::Sleep, "{scale} {x} {y}");
            assert_clear_at_rest(&state, scale);
        }
    }
}

#[test]
fn pursuit_keeps_turns_even_when_moves_arrive_in_one_frame() {
    let mut world = ready();
    cursor(&mut world, 600., 300.);
    cursor(&mut world, 600., 540.);
    let first = tick(&mut world, 6);
    assert_eq!(first.cursor_pos, (600., 540.));
    assert!(
        first.cat_pos.1 < 318.,
        "jumped diagonally: {:?}",
        first.cat_pos
    );
    let mut rounded_corner = false;
    let mut ran = false;
    let mut walked_after_run = false;
    for _ in 0..210 {
        let s = tick(&mut world, 1);
        rounded_corner |= s.cat_pos.0 > 514. && s.cat_pos.1 < 345.;
        if s.cat_pos.1 > 430. {
            assert!(rounded_corner, "cut the corner at {:?}", s.cat_pos);
        }
        ran |= s.action == CatAction::Run;
        walked_after_run |= ran && s.action == CatAction::Walk;
    }
    assert!(rounded_corner && walked_after_run);
    assert_clear_at_rest(&world.snapshot(), 1.);
}

#[test]
fn pursuit_watches_small_movements_and_leaves_room_to_chase() {
    let mut world = ready();
    let origin = world.snapshot().cat_pos;
    cursor(&mut world, 300., 307.);
    let watched = tick(&mut world, 12);
    assert!(watched.eye_look.0.abs() > 0.1);
    assert!((watched.cat_pos.0 - origin.0).hypot(watched.cat_pos.1 - origin.1) < 0.5);
    for frame in 1..=40 {
        cursor(&mut world, 300. + 6. * frame as f32, 307.);
        world.step(DT);
    }
    let chasing = world.snapshot();
    assert!(chasing.cursor_pos.0 - hotspot(&chasing, 1.).0 > 60.);
    assert_clear_at_rest(&tick(&mut world, 150), 1.);
}

#[test]
fn pursuit_remembers_how_playful_the_cat_was_but_forgets_old_screen_positions() {
    let mut rested = ready();
    let mut playing = ready();
    tick(&mut rested, 480);
    for frame in 1..=240 {
        cursor(&mut playing, 300. + 5. * frame as f32, 300.);
        playing.step(DT);
    }
    let travel = |world: &mut CatWorld| {
        change_screen(world, 500., 300.);
        let before = world.snapshot().cat_pos;
        cursor(world, 320., 300.);
        let after = tick(world, 21).cat_pos;
        before.0 - after.0
    };
    let slow = travel(&mut rested);
    let quick = travel(&mut playing);
    assert!(
        slow > 5. && quick > slow + 25.,
        "rested={slow}, playing={quick}"
    );
    for world in [&mut playing, &mut rested] {
        assert_clear_at_rest(&tick(world, 180), 1.);
    }
}

#[test]
fn resting_cat_steps_back_and_keeps_the_hover_target_clear_until_clicked() {
    for fps in [15, 60, 120] {
        let mut world = ready();
        world.dot_mode = DotMode::Smart;
        let initial = world.snapshot().cat_pos;
        let mut stepped = false;
        let mut previous = initial;
        for i in 1..=fps * 5 {
            world.step(1. / fps as f32);
            let s = world.snapshot();
            assert_eq!(s.cursor_pos, (300., 300.));
            let delta = (s.cat_pos.0 - previous.0).hypot(s.cat_pos.1 - previous.1);
            assert!(delta < 340. / fps as f32, "jump {delta} at {fps} fps");
            previous = s.cat_pos;
            stepped |= s.action == CatAction::Walk && s.cat_vel.0.hypot(s.cat_vel.1) > 20.;
            if i >= fps * 3 / 2 {
                assert!(
                    s.cat_pos.1 < 260. || (s.cat_pos.0 - 300.).abs() > 93.,
                    "{s:?}"
                );
                assert_eq!(s.dot_alpha, 0.);
            }
        }
        assert!(stepped);
        assert_eq!(world.snapshot().action, CatAction::Sleep);
        cursor(&mut world, 303., 300.);
        assert_eq!(tick(&mut world, 5).cat_pos, previous);
        tap(&mut world, MouseButton::Right);
        assert_eq!(world.snapshot().action, CatAction::PawRight);
        let strike = tick(&mut world, 11);
        assert_eq!(strike.click_ripple, Some(((303., 300.), 0.)));
        let (x, y) = hotspot(&strike, 1.);
        assert!((x - 303.).hypot(y - 300.) < 4.);
    }
}

#[test]
fn holding_the_button_keeps_the_cat_from_backing_off() {
    let mut world = ready();
    world.push_input(GlobalInput::MouseDown(MouseButton::Left));
    let held = tick(&mut world, 300);
    assert_eq!(held.action, CatAction::Idle);
    let (x, y) = hotspot(&held, 1.);
    assert!((x - 300.).hypot(y - 300.) < 1.);
    world.push_input(GlobalInput::MouseUp(MouseButton::Left));
    let moved = tick(&mut world, 123);
    assert_eq!(moved.action, CatAction::Sit);
    assert_clear_at_rest(&moved, 1.);
}

#[test]
fn pursuit_resumes_after_slow_drift_without_snapping_back_to_the_old_pointer() {
    let mut world = ready();
    let resting = tick(&mut world, 120).cat_pos;
    let mut previous = resting;
    for i in 1..=80 {
        cursor(&mut world, 300. - 2. * i as f32, 300.);
        let state = tick(&mut world, 1);
        assert!((state.cat_pos.0 - previous.0).hypot(state.cat_pos.1 - previous.1) < 10.);
        previous = state.cat_pos;
    }
    assert!(previous.0 < resting.0 - 90.);
}

#[test]
fn pursuit_accelerates_with_distance_and_keeps_time_across_refresh_rates() {
    let travel = |fps: i32, distance: f32| {
        let mut world = ready();
        cursor(&mut world, 300. - distance, 300.);
        let mut ran = false;
        for _ in 0..fps / 3 {
            world.step(1. / fps as f32);
            ran |= world.snapshot().gait == CatAction::Run;
        }
        let (x, _) = hotspot(&world.snapshot(), 1.);
        (300. - x, ran)
    };
    let (walk, running) = travel(60, 66.);
    assert!(!running && walk > 10.);
    let (run, running) = travel(60, 570.);
    assert!(running && run > 3. * walk);
    for fps in [15, 30, 120, 240] {
        let (distance, running) = travel(fps, 570.);
        assert!(
            running && (distance - run).abs() < 12.,
            "fps={fps} at {distance}, 60 fps at {run}"
        );
    }
}

#[test]
fn clicking_during_a_chase_discards_the_old_route() {
    let mut world = ready();
    cursor(&mut world, 930., 300.);
    tick(&mut world, 10);
    cursor(&mut world, 520., 660.);
    tap(&mut world, MouseButton::Middle);
    let mut hit = false;
    for _ in 0..240 {
        let s = tick(&mut world, 1);
        assert!(s.cat_pos.0 < 710., "{s:?}");
        if let Some((pos, 0.)) = s.click_ripple {
            assert_eq!(pos, (520., 660.));
            let (x, y) = hotspot(&s, 1.);
            assert!((x - 520.).hypot(y - 660.) < 12.);
            hit = true;
        }
    }
    assert!(hit);
    assert_clear_at_rest(&world.snapshot(), 1.);
}

#[test]
fn a_sleepy_stretch_does_not_consume_the_route_while_the_feet_are_frozen() {
    let mut world = ready();
    let sleeping = tick(&mut world, 300);
    cursor(&mut world, 288., 300.);
    let stretching = tick(&mut world, 160);
    assert_eq!(stretching.action, CatAction::WakeUp);
    assert_eq!(stretching.cat_pos, sleeping.cat_pos);
    let mut previous = stretching.cat_pos;
    for _ in 0..60 {
        let s = tick(&mut world, 1);
        let distance = (s.cat_pos.0 - previous.0).hypot(s.cat_pos.1 - previous.1);
        assert!(distance < 9., "jumped {distance} after stretching");
        previous = s.cat_pos;
    }
}

mod behavior;
mod sleep_timing;

#[test]
fn a_hind_paw_checks_the_ground_before_slow_backward_steps() {
    for fps in [15, 60, 240] {
        let mut w = ready();
        let start = w.snapshot().cat_pos;
        let mut previous_phase = 0.;
        let mut longest_probe = 0.0f32;
        let mut peak = 0.0f32;
        let mut moving = 0.;
        let mut probing = 0.;
        let dt = 1. / fps as f32;
        for _ in 0..fps * 3 {
            w.step(dt);
            let s = w.snapshot();
            if let Some(progress) = s.retreat_progress {
                assert_eq!(s.gait, CatAction::Walk);
                if progress == 0. {
                    assert_eq!(s.cat_pos, start);
                    longest_probe = longest_probe.max(s.retreat_probe);
                    probing += dt;
                } else {
                    assert!(s.gait_phase < previous_phase);
                    previous_phase = s.gait_phase;
                    moving += dt;
                    let velocity = s.cat_vel.0.hypot(s.cat_vel.1);
                    peak = peak.max(velocity);
                    assert!(s.cat_vel.0 * s.yaw.cos() + s.cat_vel.1 * s.yaw.sin() < 0.001);
                }
            }
        }
        assert!(longest_probe > 0.75 && (0.18..0.31).contains(&probing));
        assert!(
            moving > 1.1 && peak < 40. * 2.4 * MODEL_SCALE,
            "moving {moving} peak {peak}"
        );
        assert_clear_at_rest(&w.snapshot(), 1.);
    }
}

#[test]
fn pointer_movement_or_click_cancels_the_probe_without_teleporting() {
    for frame in [26, 50] {
        let mut w = ready();
        let at = tick(&mut w, frame);
        assert!(at.retreat_progress.is_some());
        let mut other = w.clone();
        cursor(&mut w, 340., 301.);
        let next = tick(&mut w, 1);
        assert!(next.retreat_progress.is_none());
        assert!((next.cat_pos.0 - at.cat_pos.0).hypot(next.cat_pos.1 - at.cat_pos.1) < 6.);
        tap(&mut other, MouseButton::Left);
        assert!(other.snapshot().retreat_progress.is_none());
        let hit = tick(&mut other, 11);
        assert_eq!(hit.click_ripple, Some(((300., 300.), 0.)));
        let (x, y) = hotspot(&hit, 1.);
        assert!((x - 300.).hypot(y - 300.) < 1.);
    }
}

#[test]
fn a_pointer_that_doubles_back_does_not_send_the_cat_to_the_old_tip() {
    for y in [300., 315.] {
        let mut w = ready();
        cursor(&mut w, 900., 300.);
        cursor(&mut w, 380., y);
        let mut reach = 0.0f32;
        for _ in 0..90 {
            let s = tick(&mut w, 1);
            reach = reach.max(hotspot(&s, 1.).0);
        }
        assert!(reach < 430., "still chasing the far end: {reach}");
        assert_clear_at_rest(&tick(&mut w, 180), 1.);
    }
}

#[test]
fn fast_circle_takes_a_shortcut_without_jumping_or_replaying_the_loop() {
    for fps in [30, 60, 120, 240] {
        let mut w = CatWorld::new(PhysicsParams::default());
        w.set_follow(tight());
        let mut prev: Option<(f32, f32)> = None;
        let mut travel = 0.;
        let mut started_retreat = false;
        let mut previous_speed = 0.;
        for frame in 0..fps * 3 {
            let a = std::f32::consts::TAU * (frame.min(fps) as f32 / fps as f32);
            cursor(&mut w, 480. + 265. * a.cos(), 260. - 160. * a.sin());
            w.step(1. / fps as f32);
            let s = w.snapshot();
            if s.retreat_progress.is_some() {
                assert!(previous_speed < 90., "sudden stop from {previous_speed}");
                started_retreat = true;
                break;
            }
            if let Some((x, y)) = prev {
                let delta = (s.cat_pos.0 - x).hypot(s.cat_pos.1 - y);
                assert!(delta < 1200. / fps as f32, "jump {delta} at {fps} fps");
                travel += delta;
            }
            previous_speed = s.cat_vel.0.hypot(s.cat_vel.1);
            prev = Some(s.cat_pos);
        }
        assert!(started_retreat);
        assert!(
            travel > 160. && travel < 1050.,
            "{fps} fps, travelled {travel} on a 1355 pt loop"
        );
    }
}

mod circle;
mod movement;
