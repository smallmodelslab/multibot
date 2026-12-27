//! What can only be known by running it: both kinds of connection with a peer
//! of its own on this computer, and the echo taken out of a room's sound.

#[path = "../examples/loop/far.rs"]
mod far;

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use futures::{StreamExt as _, channel::mpsc::unbounded, executor::block_on};
use gpui::{RenderImage, size};
use serde_json::json;

use crate::{
    audio::{BLOCK, Cleaner, Echo, RATE},
    hearing::loudness,
    opus,
    rtc::{Carries, Event, Peer},
    screen::session::{Input, Said, Session, Told},
    sound::Voice,
};

/// How much of a sound is at one pitch, from 0 to 1.
fn pitched(samples: &[f32], pitch: f32) -> f32 {
    let turn = |at: usize| TAU * pitch * at as f32 / RATE as f32;
    let along = |wave: fn(f32) -> f32| -> f32 {
        samples
            .iter()
            .enumerate()
            .map(|(at, sample)| sample * wave(turn(at)))
            .sum()
    };
    let there = along(f32::sin).hypot(along(f32::cos)) * 2. / samples.len() as f32;
    there / (loudness(samples) * 2f32.sqrt())
}

#[test]
fn a_voice_goes_out_and_comes_back() {
    let voice = Arc::new(Mutex::new(Voice::new()));
    let coming = voice.clone();
    let (tell, told) = mpsc::channel();
    let (peer, offer) = Peer::offer(Carries::Voice, move |event| match event {
        Event::Connected => tell.send(()).unwrap(),
        Event::Sound { at, packet } => coming.lock().unwrap().came(at, packet),
        _ => {}
    })
    .unwrap();
    let answer = far::parrot(&offer, Duration::ZERO).unwrap();
    block_on(peer.answer(answer)).unwrap();
    told.recv_timeout(Duration::from_secs(10)).unwrap();

    let mut encoder = opus::Encoder::new();
    let mut heard = Vec::new();
    let began = Instant::now();
    for frame in 0..100 {
        let samples: [f32; opus::FRAME] = std::array::from_fn(|at| {
            0.3 * (TAU * 440. * (frame * opus::FRAME + at) as f32 / RATE as f32).sin()
        });
        peer.line().sound(encoder.encode(&samples));
        for _ in 0..opus::FRAME / BLOCK {
            let mut block = [0.; BLOCK];
            voice.lock().unwrap().play(&mut block);
            heard.extend(block);
        }
        let next = began + Duration::from_millis(20) * (frame as u32 + 1);
        thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let last = &heard[heard.len() - RATE / 2..];
    assert!(
        (loudness(last) - 0.3 / 2f32.sqrt()).abs() < 0.03,
        "{}",
        loudness(last)
    );
    assert!(pitched(last, 440.) > 0.95, "{}", pitched(last, 440.));
}

#[test]
fn a_screen_shows_and_takes_input() {
    let (tell, mut told) = unbounded();
    let (mut session, offer) = Session::offer(0, tell).unwrap();
    let (ask, asked) = mpsc::channel();
    let answer = far::screen(&offer, ask).unwrap();
    let began = Instant::now();
    let mut sizes = Vec::new();
    block_on(async {
        session.answer(answer).await.unwrap();
        while sizes.len() < 2 {
            assert!(began.elapsed() < Duration::from_secs(20), "{sizes:?}");
            match told.next().await.unwrap() {
                Told::Open => session.opened(),
                Told::Said(Said::Status(status)) => session.status = Some(status),
                Told::Said(Said::Reply { id, ok, error }) => {
                    assert!(ok, "{error:?}");
                    session.replied(id, None);
                }
                Told::Said(_) => {}
                Told::Failed => panic!("the connection failed"),
                Told::Frame => {
                    let Some(frame) = session.frame() else {
                        continue;
                    };
                    let shown = frame.size(0).map(|length| length.0);
                    if sizes.last() != Some(&shown) {
                        assert_bars(&frame);
                        sizes.push(shown);
                        // Shown half as large, it comes half as large.
                        session.fit(
                            size((far::WIDTH / 2) as i32, (far::HEIGHT / 2) as i32)
                                .map(gpui::DevicePixels),
                        );
                    }
                }
            }
        }
    });
    assert_eq!(sizes, [size(1280, 720), size(640, 360)]);

    session.input(&[
        Input::Move { x: 12, y: 34 },
        Input::Key {
            key: "a",
            down: true,
        },
    ]);
    let events = asked
        .iter()
        .find(|request| request["op"] == "input")
        .map(|request| request["events"].clone());
    let expected = json!([
        { "type": "move", "x": 12, "y": 34 },
        { "type": "key", "key": "a", "down": true },
    ]);
    assert_eq!(events, Some(expected));
}

/// The colours of the bars at its top, blue first.
fn assert_bars(frame: &RenderImage) {
    let width = frame.size(0).width.0 as usize;
    let pixels = frame.as_bytes(0).unwrap();
    let bars = [
        [191, 191, 191],
        [0, 191, 191],
        [191, 191, 0],
        [0, 191, 0],
        [191, 0, 191],
        [0, 0, 191],
        [191, 0, 0],
    ];
    for (bar, expected) in bars.into_iter().enumerate() {
        let at = (width * 8 + width * (2 * bar + 1) / (2 * bars.len())) * 4;
        for (color, expected) in pixels[at..at + 3].iter().zip(expected) {
            assert!(
                color.abs_diff(expected) < 12,
                "bar {bar}: {:?}",
                &pixels[at..at + 3]
            );
        }
    }
}

/// Something like a voice: a buzz at a changing pitch, in syllables.
fn babble(seconds: usize, pitch: f32) -> Vec<f32> {
    let mut phase = 0.;
    (0..seconds * RATE)
        .map(|at| {
            let time = at as f32 / RATE as f32;
            phase += pitch * (1. + 0.2 * (time * 1.7).sin()) / RATE as f32;
            let buzz: f32 = (1..20)
                .map(|over| (TAU * phase * over as f32).sin() / over as f32)
                .sum();
            buzz * 0.15 * (TAU * 2.3 * time).sin().max(0.)
        })
        .collect()
}

#[test]
fn the_bot_is_not_heard_over_the_microphone_but_the_user_is() {
    let echo = Echo::default();
    let mut cleaner = Cleaner::new(RATE, echo.clone());
    let bot = babble(12, 130.);
    let user = babble(12, 210.);
    // The room: what plays comes back 40 ms later, more quietly.
    let delay = RATE / 25;
    let mut cleaned = Vec::new();
    for at in (0..bot.len()).step_by(BLOCK) {
        echo.played(&bot[at..at + BLOCK]);
        let block: Vec<f32> = (at..at + BLOCK)
            .map(|at| {
                let back = at.checked_sub(delay).map_or(0., |at| bot[at] * 0.4);
                // The user speaks in the last four seconds.
                back + if at >= 8 * RATE { user[at] * 0.5 } else { 0. }
            })
            .collect();
        cleaned.extend_from_slice(cleaner.clean(RATE, &block));
    }
    let alone = loudness(&cleaned[5 * RATE..8 * RATE]);
    let both = loudness(&cleaned[9 * RATE..]);
    assert!(alone < 0.005, "the bot is heard: {alone}");
    assert!(both > 0.02, "the user isn't heard: {both}");
}
