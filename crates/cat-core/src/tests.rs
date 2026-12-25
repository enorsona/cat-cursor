use super::*;

const DT: f32 = 1. / 60.;
fn cursor(world: &mut CatWorld, x: f32, y: f32) {
    world.push_input(GlobalInput::PointerMove { x, y });
}
fn ready() -> CatWorld {
    let mut world = CatWorld::new(PhysicsParams::default());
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
        cursor(&mut world, 100., 200.);
        let s = world.snapshot();
        assert!(s.has_cursor);
        assert_eq!(s.cursor_pos, (100., 200.));
        let (x, y) = hotspot(&s, scale);
        assert!((x - 100. - offset.0).hypot(y - 200. - offset.1) < 0.01);
        cursor(&mut world, 500., 400.);
        assert_eq!(world.snapshot().cursor_pos, (500., 400.));
        assert_eq!(world.snapshot().cat_pos, s.cat_pos);
        let settled = tick(&mut world, 180);
        let (x, y) = hotspot(&settled, scale);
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
    for i in 1..=35 {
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
    assert!((15..=17).contains(&start.unwrap()));
    assert!((25..=27).contains(&hit.unwrap()));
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
    assert_eq!(tick(&mut world, 59).action, CatAction::Idle);
    assert_eq!(tick(&mut world, 2).action, CatAction::Sit);
    assert_eq!(tick(&mut world, 70).action, CatAction::Sit);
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

    for _ in 0..45 {
        world.step(1.0 / 60.0);
    }
    assert_eq!(world.snapshot().action, CatAction::Sit);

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
        assert_eq!(world.snapshot().action, CatAction::Idle);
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
            assert_ne!(tick(&mut world, 10).action, CatAction::Purr360);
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
    assert_eq!(settled.direction, Direction8::SouthWest);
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
        assert_eq!(next.action, CatAction::Idle);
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
fn rescaling_a_sleeping_cat_keeps_the_hotspot_and_does_not_wake_it() {
    let mut world = ready();
    assert_eq!(tick(&mut world, 240).action, CatAction::Sleep);
    for scale in [0.5, 2., 1.] {
        world.params.cat_scale = scale;
        let s = tick(&mut world, 1);
        assert_eq!(s.action, CatAction::Sleep);
        assert_eq!(s.cat_vel, (0., 0.));
        let (x, y) = hotspot(&s, scale);
        assert!((x - 300.).hypot(y - 300.) < 0.01, "{s:?}");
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
        let (px, py) = hotspot(&state, 1.);
        assert!((px - x).hypot(py - y) < 1.);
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
            change_screen(&mut world, x, y);
            let state = tick(&mut world, 340);
            assert_eq!(state.action, CatAction::Sleep, "{scale} {x} {y}");
            let (px, py) = hotspot(&state, scale);
            assert!((px - x).hypot(py - y) < 1., "{scale} {x} {y}");
        }
    }
}
