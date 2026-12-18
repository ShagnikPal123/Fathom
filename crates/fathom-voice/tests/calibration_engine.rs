mod common;
use common::*;
use fathom_voice::audio::FRAME_LEN;
use fathom_voice::calibration::{Advice, Calibration, Calibrator};
use fathom_voice::stt::FnStt;
use fathom_voice::{Input, Mode, PipelineConfig, SelfSoundGate, VoiceEvent, spawn};
use std::time::Duration;

fn calibrate(speech_db: f32, noise_db: f32) -> Result<(Calibration, Vec<Advice>), Advice> {
    let mut c = Calibrator::new();
    for f in noise(2.0, noise_db, 1).as_chunks::<FRAME_LEN>().0.iter() {
        c.add_noise_frame(f);
    }
    for f in speech(3.0, speech_db, noise_db, 2)
        .as_chunks::<FRAME_LEN>()
        .0
        .iter()
    {
        c.add_speech_frame(f);
    }
    c.finish()
}

#[test]
fn soft_talker_gets_more_gain_than_loud_talker() {
    let (soft, _) = calibrate(-40.0, -62.0).unwrap();
    let (loud, _) = calibrate(-14.0, -62.0).unwrap();
    assert!(soft.input_gain > 4.0, "{}", soft.input_gain);
    assert!(loud.input_gain < 1.0, "{}", loud.input_gain);
}

#[test]
fn far_mic_and_noisy_room_produce_advice() {
    let (_, adv) = calibrate(-44.0, -52.0).unwrap();
    assert!(adv.contains(&Advice::TooQuiet), "{adv:?}");
    let (_, adv) = calibrate(-20.0, -34.0).unwrap();
    assert!(adv.contains(&Advice::NoisyRoom), "{adv:?}");
}

#[test]
fn nothing_said_is_reported() {
    let mut c = Calibrator::new();
    for f in noise(2.0, -60.0, 1).as_chunks::<FRAME_LEN>().0.iter() {
        c.add_noise_frame(f);
        c.add_speech_frame(f);
    }
    assert_eq!(c.finish().unwrap_err(), Advice::NoSpeechHeard);
    assert_eq!(
        Calibrator::new().finish().unwrap_err(),
        Advice::NoNoiseSample
    );
}

#[test]
fn calibration_roundtrips_json_and_makes_a_soft_voice_usable() {
    let (cal, _) = calibrate(-56.0, -70.0).unwrap();
    assert_eq!(Calibration::from_json(&cal.to_json()).unwrap(), cal);
    // With the calibration applied a soft voice (below the default trigger floor) is heard.
    let soft = concat(&[
        noise(1.0, -70.0, 1),
        speech(1.5, -56.0, -70.0, 9),
        noise(1.2, -70.0, 2),
    ]);
    let mk = |c: Option<&Calibration>| {
        let mut p = fathom_voice::Pipeline::new(
            PipelineConfig {
                mode: Mode::AlwaysOn,
                ..Default::default()
            },
            FnStt(|_: &[f32]| "open notes".to_string()),
        );
        if let Some(c) = c {
            p.apply_calibration(c);
        }
        commands(&without_levels(run(&mut p, &soft, Default::default())))
    };
    assert!(
        mk(None).is_empty(),
        "uncalibrated default should miss a very soft voice"
    );
    assert_eq!(mk(Some(&cal)), vec!["open notes"]);
}

fn wav_roundtrip(samples: &[f32]) -> Vec<f32> {
    let dir = std::env::temp_dir().join(format!("fathom-voice-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fixture.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for s in samples {
        w.write_sample((s * 32767.0) as i16).unwrap();
    }
    w.finalize().unwrap();
    let out = hound::WavReader::open(&path)
        .unwrap()
        .into_samples::<i16>()
        .map(|s| s.unwrap() as f32 / 32768.0)
        .collect();
    let _ = std::fs::remove_dir_all(dir);
    out
}

#[test]
fn threaded_engine_end_to_end_from_a_wav_file() {
    let audio = wav_roundtrip(&concat(&[
        noise(1.0, -60.0, 1),
        speech(2.0, -22.0, -60.0, 5),
        noise(1.2, -60.0, 2),
    ]));
    let h = spawn(
        PipelineConfig {
            mode: Mode::WakePhrase,
            ..Default::default()
        },
        FnStt(|_: &[f32]| "Hey Fathom open the calculator".to_string()),
        SelfSoundGate::new(),
    );
    let tx = h.audio_sender();
    // Odd-sized chunks, as a real device callback would deliver.
    for c in audio.chunks(441) {
        tx.send(Input::Audio(c.to_vec())).unwrap();
    }
    let mut got = Vec::new();
    while let Ok(e) = h.events.recv_timeout(Duration::from_secs(5)) {
        let done = matches!(e, VoiceEvent::Command { .. });
        got.push(e);
        if done {
            break;
        }
    }
    assert!(got.contains(&VoiceEvent::WakeHeard), "{got:?}");
    assert!(
        got.contains(&VoiceEvent::Command {
            text: "open the calculator".into()
        }),
        "{got:?}"
    );
    h.shutdown().unwrap();
}

#[test]
fn engine_push_to_talk_release_ordering_and_gate_sharing() {
    let gate = SelfSoundGate::new();
    let h = spawn(
        PipelineConfig {
            mode: Mode::PushToTalk,
            ..Default::default()
        },
        FnStt(|_: &[f32]| "scroll down".to_string()),
        gate.clone(),
    );
    let tx = h.audio_sender();
    tx.send(Input::Audio(noise(0.5, -60.0, 1))).unwrap();
    h.ptt_down();
    tx.send(Input::Audio(speech(1.0, -22.0, -60.0, 3))).unwrap();
    h.ptt_up(); // sent after the audio: must land after it
    let mut cmd = None;
    while let Ok(e) = h.events.recv_timeout(Duration::from_secs(5)) {
        if let VoiceEvent::Command { text } = e {
            cmd = Some(text);
            break;
        }
    }
    assert_eq!(cmd.as_deref(), Some("scroll down"));
    gate.mute_for(Duration::from_millis(5)); // handle clones are cheap and shareable
    h.shutdown().unwrap();
}
