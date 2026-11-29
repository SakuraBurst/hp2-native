//! Task 011: hand-built checks of the ported state-8 rules that do not need the image: `rand()`,
//! the pad edges, the update (wrap, both buttons, idle confirm, exit), the fade-out timing and the
//! effect branches of `fn_00012654` on synthetic tables.

use hp2_potter_language_frame::FrameError;
use hp2_potter_language_frame::background::{BackgroundState, Effect, background_frame};
use hp2_potter_language_frame::input::{Pad, buttons, held_from_reply};
use hp2_potter_language_frame::ot::{Element, OrderingTable};
use hp2_potter_language_frame::rng::{Rand, RandSite};
use hp2_potter_language_frame::transition::{FADE_OUT_CALLBACK, Transition};
use hp2_potter_language_frame::update::{
    AudioCall, ConfirmCause, IDLE_CONFIRM_FRAMES, UpdateOutcome, UpdateState, update,
};
use hp2_potter_language_frame::usgam::Tables;
use hp2_psx_gpu_subset::Gp0;

#[test]
fn rand_is_the_ansi_generator_of_the_trace() {
    // Seeds at consecutive state-8 draws of the task-010 trace (one call per frame).
    let mut r = Rand::new(3_554_416_254);
    r.call(RandSite::World);
    assert_eq!(r.seed(), 2_802_067_423);
    r.call(RandSite::World);
    assert_eq!(r.seed(), 3_596_950_572);
    let calls = r.take_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].seed_before, 2_802_067_423);
    assert_eq!(calls[1].value, (3_596_950_572 >> 16) & 0x7fff);
    assert!(r.take_calls().is_empty());
    assert_eq!(RandSite::World.address(), 0x0002_2A0C);
    assert_eq!(RandSite::TimerSound.address(), 0x0001_26D0);
}

#[test]
fn a_held_button_gives_one_pressed_edge() {
    let mut pad = Pad::default();
    let mut pressed = Vec::new();
    for b in [
        0,
        buttons::LEFT,
        buttons::LEFT,
        buttons::LEFT,
        0,
        buttons::LEFT,
    ] {
        pad.sample(b);
        pad.edges();
        pressed.push((pad.pressed, pad.released));
    }
    let l = u32::from(buttons::LEFT);
    assert_eq!(pressed, [(0, 0), (l, 0), (0, 0), (0, 0), (0, l), (l, 0)]);
    assert_eq!(held_from_reply(0xffff), 0);
    assert_eq!(held_from_reply(0xbfff), buttons::CROSS);
}

fn pad_with(pressed: u16, held: u16) -> Pad {
    Pad {
        held: u32::from(held),
        previous: u32::from(held),
        pressed: u32::from(pressed),
        released: 0,
    }
}

fn idle_transition() -> Transition {
    Transition {
        callback: 0,
        done: 1,
        level: -81,
        step: 0x20,
    }
}

#[test]
fn navigation_wraps_on_both_sides_and_resets_the_idle_count() {
    let mut t = idle_transition();
    let mut audio = Vec::new();
    let mut st = UpdateState {
        selected: 2,
        frames_in_state: 100,
    };
    let right = pad_with(buttons::RIGHT, buttons::RIGHT);
    assert_eq!(
        update(&mut st, &right, &mut t, &mut audio),
        UpdateOutcome::Continue
    );
    assert_eq!((st.selected, st.frames_in_state), (0, 0), "2 -> 0");
    let left = pad_with(buttons::LEFT, buttons::LEFT);
    update(&mut st, &left, &mut t, &mut audio);
    assert_eq!(st.selected, 2, "0 -> 2");
    update(&mut st, &left, &mut t, &mut audio);
    assert_eq!(st.selected, 1);
    // Both in one frame: down then up.
    let both = pad_with(
        buttons::LEFT | buttons::RIGHT,
        buttons::LEFT | buttons::RIGHT,
    );
    update(&mut st, &both, &mut t, &mut audio);
    assert_eq!(st.selected, 1);
    assert_eq!(audio, vec![AudioCall::UpdateSound { variant: 0 }; 5]);
    // No button: the idle count grows.
    let none = pad_with(0, 0);
    update(&mut st, &none, &mut t, &mut audio);
    assert_eq!(st.frames_in_state, 1);
    assert!(!t.active());
}

#[test]
fn cross_or_7201_idle_frames_start_the_fade_and_its_end_leaves_state_8() {
    let mut audio = Vec::new();
    let mut t = idle_transition();
    let mut st = UpdateState {
        selected: 1,
        frames_in_state: 5,
    };
    let cross = pad_with(
        buttons::CROSS | buttons::LEFT,
        buttons::CROSS | buttons::LEFT,
    );
    assert_eq!(
        update(&mut st, &cross, &mut t, &mut audio),
        UpdateOutcome::Confirmed(ConfirmCause::Cross)
    );
    assert_eq!(st.selected, 1, "the confirm path ignores LEFT");
    assert_eq!(
        audio,
        [
            AudioCall::UpdateSound { variant: 1 },
            AudioCall::TransitionAudio
        ]
    );
    assert_eq!(
        t,
        Transition {
            callback: FADE_OUT_CALLBACK,
            done: 0,
            level: 0,
            step: 0x20
        }
    );
    // While the callback runs the update only polls done.
    let none = pad_with(0, 0);
    let mut frames = 0;
    let mut levels = Vec::new();
    loop {
        let mut ot = OrderingTable::new(0x400);
        let fade = t.frame(&mut ot).expect("fade").expect("callback ran");
        levels.push(fade.level_drawn);
        frames += 1;
        let entry = ot.entry(0);
        if fade.level_drawn >= 0x100 {
            assert_eq!(entry.len(), 1);
            assert!(matches!(&entry[0].1[0], Gp0::Rectangle(r) if r.opcode == 0x60));
        } else {
            assert_eq!(entry.len(), 2, "DR_MODE then TILE");
            assert!(matches!(&entry[0].1[0], Gp0::TexPage(0x348)));
            assert!(
                matches!(&entry[1].1[0], Gp0::Rectangle(r) if r.opcode == 0x62 && r.color & 0xff == fade.level_drawn as u32)
            );
        }
        assert!(entry.iter().all(|(e, _)| *e == Element::FadeOverlay));
        let outcome = update(&mut st, &none, &mut t, &mut audio);
        if outcome == UpdateOutcome::Exit {
            break;
        }
        assert_eq!(outcome, UpdateOutcome::Continue);
        assert!(frames < 20);
    }
    assert_eq!(frames, 11);
    assert_eq!(levels, (0..11).map(|k| k * 0x20).collect::<Vec<_>>());
    // The idle confirm.
    let mut t = idle_transition();
    let mut st = UpdateState {
        selected: 2,
        frames_in_state: IDLE_CONFIRM_FRAMES - 1,
    };
    assert_eq!(
        update(&mut st, &none, &mut t, &mut audio),
        UpdateOutcome::Confirmed(ConfirmCause::IdleTimeout)
    );
    let mut t = idle_transition();
    let mut st = UpdateState {
        selected: 2,
        frames_in_state: IDLE_CONFIRM_FRAMES - 2,
    };
    assert_eq!(
        update(&mut st, &none, &mut t, &mut audio),
        UpdateOutcome::Continue
    );
}

fn tables(levels: &[i16]) -> Tables {
    Tables {
        sine: vec![0; 4096],
        rotation: [0; 9],
        translation: [0; 3],
        glyph_nibbles: [0; 16],
        icon_codes: [0; 15],
        icon_rows: [0; 8],
        term_move_words: [0; 4],
        term_end: [0; 5],
        wad_format: String::new(),
        wad_suffix: String::new(),
        strings_name: String::new(),
        ttl1_name: String::new(),
        ttl2_name: String::new(),
        fl3_name: String::new(),
        ttl3_name: String::new(),
        flash_levels: levels.to_vec(),
        string_table_names: Vec::new(),
    }
}

fn idle_bg(countdown: i32) -> BackgroundState {
    BackgroundState {
        state_index: 8,
        g_7db58: 0,
        g_7e468: 0,
        flash_state: 0,
        flash_countdown: countdown,
        pad_bits: 0,
        scroll: 0,
    }
}

#[test]
fn the_effect_branches_follow_the_countdown() {
    let t = tables(&[2, 1, 0, 0xff]);
    let mut rand = Rand::new(12345);
    let mut pos = (227, 129);
    let mut sounds = Vec::new();
    let mut run = |bg: &mut BackgroundState| {
        let mut ot = OrderingTable::new(0x400);
        let r = background_frame(
            &mut ot,
            bg,
            Some(Effect {
                rand: &mut rand,
                tables: &t,
                lightning: &mut pos,
                sound_writes: &mut sounds,
            }),
        )
        .expect("frame");
        let lightning = ot.entry(0x3fe).len();
        (r, lightning)
    };
    // Countdown 4 -> 3: sound request and second timer from two rand() calls, lightning drawn.
    let mut bg = idle_bg(4);
    let (r, packets) = run(&mut bg);
    assert!(r.lightning);
    assert_eq!(
        packets, 4,
        "two strips (218 = 128 + 90 texels), each SPRT + DR_MODE"
    );
    assert!((0x1e..0x1e + 64).contains(&bg.g_7e468));
    assert_eq!(r.color, 0x80);
    // 3 -> 2: lightning again, no rand.
    let (r, _) = run(&mut bg);
    assert!(r.lightning);
    // 2 -> 1: nothing; 1 -> 0: flash state 1, new countdown, color from entry 0 (shift 2).
    let (r, _) = run(&mut bg);
    assert!(!r.lightning);
    let (r, _) = run(&mut bg);
    assert_eq!(bg.flash_state, 1);
    assert!((0xfa..0xfa + 64).contains(&bg.flash_countdown));
    assert_eq!(r.color, (0x7f >> 2) + 0x80);
    // Steps 2, 3 (shift 1, 0), 4 (0xFF -> 0x80), then the end marker -> 0xFF -> 0.
    let mut colors = Vec::new();
    let countdown = bg.flash_countdown;
    for _ in 0..5 {
        let (r, _) = run(&mut bg);
        colors.push((bg.flash_state, r.color));
    }
    assert_eq!(
        colors,
        [(2, 0xbf), (3, 0xff), (4, 0x80), (0xff, 0x80), (0, 0x80)]
    );
    assert_eq!(bg.flash_countdown, countdown, "no countdown while flashing");
    run(&mut bg);
    assert_eq!(bg.flash_countdown, countdown - 1);
    assert_eq!(sounds.len(), 1);
    assert!(matches!(sounds[0], 0x4000 | 0x5000));
}

#[test]
fn the_effect_needs_its_context_and_stops_during_a_transition() {
    let mut ot = OrderingTable::new(0x400);
    let mut bg = idle_bg(1);
    assert!(matches!(
        background_frame(&mut ot, &mut bg, None),
        Err(FrameError::Unsupported(_))
    ));
    // With a transition callback installed the effect block is skipped: no countdown, color 0x80.
    let t = tables(&[2]);
    let mut rand = Rand::new(1);
    let mut pos = (0, 0);
    let mut sounds = Vec::new();
    let mut bg = BackgroundState {
        g_7db58: FADE_OUT_CALLBACK,
        g_7e468: 1,
        ..idle_bg(1)
    };
    let mut ot = OrderingTable::new(0x400);
    let r = background_frame(
        &mut ot,
        &mut bg,
        Some(Effect {
            rand: &mut rand,
            tables: &t,
            lightning: &mut pos,
            sound_writes: &mut sounds,
        }),
    )
    .expect("frame");
    assert_eq!((bg.flash_countdown, bg.g_7e468, r.color), (1, 1, 0x80));
    assert!(rand.take_calls().is_empty());
}
