mod common;
use common::*;
use fathom_voice::stt::{FnStt, ScriptedStt};
use fathom_voice::{AgentState, FrameCtx, Mode, Pipeline, PipelineConfig, VoiceEvent};

const QUIET: f32 = -60.0;
const VOICE: f32 = -22.0;

fn cfg(mode: Mode) -> PipelineConfig {
    PipelineConfig {
        mode,
        ..Default::default()
    }
}

/// 1 s of room, speech, 1 s of room.
fn utterance(secs: f32, seed: u64) -> Vec<f32> {
    concat(&[
        noise(1.0, QUIET, 1),
        speech(secs, VOICE, QUIET, seed),
        noise(1.2, QUIET, 2),
    ])
}

/// A recogniser that reveals one word per 300 ms of audio, like a streaming model would.
fn streaming(sentence: &'static str) -> FnStt<impl FnMut(&[f32]) -> String + Send> {
    FnStt(move |pcm: &[f32]| {
        let words: Vec<&str> = sentence.split(' ').collect();
        let k = ((pcm.len() as f32 / 16_000.0 / 0.3) as usize).min(words.len());
        words[..k].join(" ")
    })
}

#[test]
fn always_on_emits_command() {
    let mut p = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["open notepad"]));
    let ev = without_levels(run(&mut p, &utterance(1.5, 7), FrameCtx::default()));
    assert_eq!(commands(&ev), vec!["open notepad"]);
    assert_eq!(kinds(&ev).first(), Some(&"start"));
}

#[test]
fn short_click_is_discarded_not_transcribed() {
    let mut p = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["should not appear"]));
    let audio = concat(&[
        noise(1.0, QUIET, 1),
        speech(0.08, VOICE, QUIET, 3),
        noise(1.0, QUIET, 2),
    ]);
    let ev = without_levels(run(&mut p, &audio, FrameCtx::default()));
    assert!(commands(&ev).is_empty(), "{ev:?}");
    assert!(p.stt_mut().calls.is_empty());
}

#[test]
fn wake_phrase_activates_and_strips() {
    let mut p = Pipeline::new(
        cfg(Mode::WakePhrase),
        ScriptedStt::new(["Hey Fathom, open Notepad"]),
    );
    let ev = without_levels(run(&mut p, &utterance(2.0, 9), FrameCtx::default()));
    let k = kinds(&ev);
    assert!(k.contains(&"wake"), "{k:?}");
    assert_eq!(commands(&ev), vec!["open Notepad"]);
    // WakeHeard exactly once even though both a partial and the final saw it.
    assert_eq!(k.iter().filter(|x| **x == "wake").count(), 1);
}

#[test]
fn speech_without_wake_phrase_is_ignored_and_cheap() {
    let mut p = Pipeline::new(
        cfg(Mode::WakePhrase),
        ScriptedStt::new(["so anyway I told him we should leave"]),
    );
    let ev = without_levels(run(&mut p, &utterance(6.0, 11), FrameCtx::default()));
    assert!(commands(&ev).is_empty(), "{ev:?}");
    assert!(!kinds(&ev).contains(&"wake"));
    // Probing stops after wake_probe_ms (2.5 s at 400 ms steps) and the final pass is skipped.
    assert!(
        p.stt_mut().calls.len() <= 7,
        "too many recogniser calls: {}",
        p.stt_mut().calls.len()
    );
}

#[test]
fn wake_then_command_in_separate_utterances_and_window_expiry() {
    use std::sync::{Arc, Mutex};
    let say = Arc::new(Mutex::new(String::new()));
    let s2 = say.clone();
    let mut p = Pipeline::new(
        PipelineConfig {
            follow_up_ms: 4000,
            ..cfg(Mode::WakePhrase)
        },
        FnStt(move |_: &[f32]| s2.lock().unwrap().clone()),
    );
    *say.lock().unwrap() = "hey fathom".into();
    let ev = without_levels(run(&mut p, &utterance(1.0, 4), FrameCtx::default()));
    *say.lock().unwrap() = "open notepad".into();
    let ev = [
        ev,
        without_levels(run(&mut p, &utterance(1.4, 5), FrameCtx::default())),
    ]
    .concat();
    assert_eq!(commands(&ev), vec!["open notepad"], "{ev:?}");
    assert!(kinds(&ev).contains(&"listen"));
    // Follow-up inside the window is still accepted; wait out the window and it is not.
    *say.lock().unwrap() = "type hello".into();
    let b = concat(&[utterance(1.2, 6), noise(6.0, QUIET, 8), utterance(1.2, 7)]);
    let ev2 = without_levels(run(&mut p, &b, FrameCtx::default()));
    assert_eq!(commands(&ev2), vec!["type hello"], "{ev2:?}");
    assert!(kinds(&ev2).contains(&"unlisten"));
    assert!(kinds(&ev2).contains(&"ignored"));
}

#[test]
fn partials_arrive_before_speech_ends_with_growing_stable_prefix() {
    let mut p = Pipeline::new(
        cfg(Mode::AlwaysOn),
        streaming("open notepad and type hello world"),
    );
    let audio = utterance(3.0, 13);
    let ev = without_levels(run(&mut p, &audio, FrameCtx::default()));
    let first_partial = ev
        .iter()
        .find(|(_, e)| matches!(e, VoiceEvent::Partial { .. }))
        .map(|(i, _)| *i)
        .unwrap();
    let cmd = ev
        .iter()
        .find(|(_, e)| matches!(e, VoiceEvent::Command { .. }))
        .map(|(i, _)| *i)
        .unwrap();
    assert!(
        cmd - first_partial >= 50,
        "partial should lead the final by > 1 s (frames {first_partial} vs {cmd})"
    );
    let stables: Vec<String> = ev
        .iter()
        .filter_map(|(_, e)| {
            if let VoiceEvent::Partial { stable, .. } = e {
                Some(stable.clone())
            } else {
                None
            }
        })
        .collect();
    assert!(
        stables.iter().any(|s| s.starts_with("open notepad")),
        "{stables:?}"
    );
    // The stable prefix never retracts.
    for w in stables.windows(2) {
        assert!(w[1].len() >= w[0].len(), "{stables:?}");
    }
}

#[test]
fn spoken_stop_fires_before_utterance_ends() {
    let mut p = Pipeline::new(cfg(Mode::WakePhrase), ScriptedStt::new(["hey fathom stop"]));
    p.set_agent_state(AgentState::Working);
    let ev = without_levels(run(&mut p, &utterance(3.0, 15), FrameCtx::default()));
    let k = kinds(&ev);
    assert_eq!(k.iter().filter(|x| **x == "stop").count(), 1, "{k:?}");
    assert!(k.contains(&"interrupt"));
    assert!(commands(&ev).is_empty());
    let stop_at = ev.iter().find(|(_, e)| *e == VoiceEvent::Stop).unwrap().0;
    let speech_end = (1.0 * 50.0 + 3.0 * 50.0) as usize;
    assert!(
        speech_end - stop_at > 50,
        "stop should arrive while the user is still talking"
    );
}

#[test]
fn barge_in_requires_addressing_in_wake_mode() {
    // Random speech while the agent works must not interrupt it.
    let mut p = Pipeline::new(
        cfg(Mode::WakePhrase),
        ScriptedStt::new(["unrelated chatter"]),
    );
    p.set_agent_state(AgentState::Working);
    let ev = without_levels(run(&mut p, &utterance(2.0, 17), FrameCtx::default()));
    assert!(!kinds(&ev).contains(&"interrupt"), "{ev:?}");
    // Always-on: any speech interrupts.
    let mut q = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["wait no"]));
    q.set_agent_state(AgentState::Working);
    let ev = without_levels(run(&mut q, &utterance(2.0, 17), FrameCtx::default()));
    assert!(kinds(&ev).contains(&"interrupt"));
}

#[test]
fn own_sounds_do_not_trigger_or_poison_the_floor() {
    let mut p = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["ghost"]));
    run(&mut p, &noise(1.0, QUIET, 1), FrameCtx::default());
    let floor_before = p.mode(); // keep p borrowed simply; floor checked via behaviour below
    let _ = floor_before;
    let chime = speech(0.6, -18.0, QUIET, 21);
    let gated = FrameCtx {
        gated: true,
        behind: false,
    };
    let ev = without_levels(run(
        &mut p,
        &concat(&[chime.clone(), noise(1.0, QUIET, 3)]),
        gated,
    ));
    assert!(ev.is_empty(), "gated sound must be silent: {ev:?}");
    assert!(p.stt_mut().calls.is_empty());
    // Same sound un-gated is (correctly) heard as speech: proves the gate did the work.
    let ev = without_levels(run(
        &mut p,
        &concat(&[chime, noise(1.0, QUIET, 3)]),
        FrameCtx::default(),
    ));
    assert!(kinds(&ev).contains(&"start"));
}

#[test]
fn quieter_echo_is_rejected_while_agent_speaks_but_a_real_interruption_is_not() {
    let mk = || {
        let mut p = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["stop it please"]));
        p.set_agent_state(AgentState::Speaking);
        p
    };
    let echo = concat(&[
        noise(1.0, QUIET, 1),
        speech(1.0, -48.0, QUIET, 31),
        noise(1.0, QUIET, 2),
    ]);
    let ev = without_levels(run(&mut mk(), &echo, FrameCtx::default()));
    assert!(ev.is_empty(), "echo-level audio should not trigger: {ev:?}");
    let user = concat(&[
        noise(1.0, QUIET, 1),
        speech(1.0, -24.0, QUIET, 32),
        noise(1.0, QUIET, 2),
    ]);
    let ev = without_levels(run(&mut mk(), &user, FrameCtx::default()));
    assert!(kinds(&ev).contains(&"interrupt"), "{ev:?}");
}

#[test]
fn push_to_talk_starts_instantly_and_ends_on_release() {
    let mut p = Pipeline::new(
        cfg(Mode::PushToTalk),
        ScriptedStt::new(["open the calculator"]),
    );
    run(&mut p, &noise(0.5, QUIET, 1), FrameCtx::default());
    let down = p.ptt_down();
    assert!(down.contains(&VoiceEvent::SpeechStart));
    // Speech continues; the pause mid-sentence must NOT end the utterance in PTT mode.
    let audio = concat(&[
        speech(0.8, VOICE, QUIET, 41),
        noise(1.5, QUIET, 3),
        speech(0.6, VOICE, QUIET, 42),
    ]);
    let ev = without_levels(run(&mut p, &audio, FrameCtx::default()));
    assert!(commands(&ev).is_empty());
    let up = p.ptt_up();
    assert_eq!(
        up.iter()
            .filter(|e| matches!(e, VoiceEvent::Command { text } if text == "open the calculator"))
            .count(),
        1,
        "{up:?}"
    );
}

#[test]
fn push_to_talk_ignores_accidental_tap_and_raises_interrupt() {
    let mut p = Pipeline::new(cfg(Mode::PushToTalk), ScriptedStt::new(["x"]));
    p.set_agent_state(AgentState::Working);
    let down = p.ptt_down();
    assert!(down.contains(&VoiceEvent::Interrupt));
    run(&mut p, &noise(0.06, QUIET, 1), FrameCtx::default());
    let up = p.ptt_up();
    assert_eq!(up, vec![VoiceEvent::Discarded]);
}

#[test]
fn ptt_works_in_wake_mode_without_the_wake_word_and_strips_it_if_said() {
    let mut p = Pipeline::new(
        cfg(Mode::WakePhrase),
        ScriptedStt::new(["open notes", "hey fathom open notes"]),
    );
    for _ in 0..2 {
        p.ptt_down();
        run(&mut p, &speech(1.2, VOICE, QUIET, 51), FrameCtx::default());
        let up = p.ptt_up();
        assert!(
            up.contains(&VoiceEvent::Command {
                text: "open notes".into()
            }),
            "{up:?}"
        );
    }
}

#[test]
fn backlog_skips_partials_but_not_the_final() {
    let mut p = Pipeline::new(
        cfg(Mode::AlwaysOn),
        streaming("open notepad and type hello world"),
    );
    let behind = FrameCtx {
        gated: false,
        behind: true,
    };
    let ev = without_levels(run(&mut p, &utterance(3.0, 61), behind));
    assert!(!kinds(&ev).contains(&"partial"));
    assert_eq!(commands(&ev).len(), 1);
}

#[test]
fn hallucinated_silence_is_dropped() {
    let mut p = Pipeline::new(cfg(Mode::AlwaysOn), ScriptedStt::new(["[BLANK_AUDIO]"]));
    let ev = without_levels(run(&mut p, &utterance(1.0, 71), FrameCtx::default()));
    assert!(commands(&ev).is_empty());
    assert!(kinds(&ev).contains(&"discarded"));
}
