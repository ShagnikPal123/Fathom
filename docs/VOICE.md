# Voice input (M6): `fathom-voice`

Push-to-talk and hands-free "Hey Fathom", with streaming transcripts so the agent can act while the user is still speaking.

```
mic (cpal/WASAPI) -> 16 kHz mono -> Framer (20 ms) -> gain -> VAD / PTT -> utterance buffer
                                                                   |
        SelfSoundGate (UI sounds) blocks utterance starts          v
                                                  Stt trait (Whisper today) every 400 ms
                                                                   |
   VoiceEvent: SpeechStart, WakeHeard, Partial{text, stable}, Command, Interrupt, Stop, Ignored
```

## Behaviours and where each is tested (`cargo test -p fathom-voice`, 36 tests)
| Requirement | How | Test |
|---|---|---|
| Push-to-talk: instant start, release ends speech | `ptt_down` starts capture at once (100 ms pre-roll), mid-sentence pauses do not end it, `ptt_up` finalises | `push_to_talk_*` |
| "Hey Fathom" hands-free | Wake phrase is matched on the transcript (fuzzy + mishearing aliases: "phantom", "father them"...). Only the first 2.5 s of each utterance is probed; speech without the phrase is dropped with no final transcription | `wake_phrase_activates_and_strips`, `speech_without_wake_phrase_is_ignored_and_cheap`, wake.rs unit tests |
| Follow-ups without repeating the wake word | Window opens after wake/command (`follow_up_ms`, default 6 s), then closes (`Listening(false)`) | `wake_then_command_..._window_expiry` |
| Act while speaking | `Partial{text, stable}` every 400 ms; `stable` = words two consecutive recognitions agree on | `partials_arrive_before_speech_ends_...` |
| Interrupt mid-speech | `Interrupt` when addressed speech starts while agent is Working/Speaking; spoken "stop/cancel/never mind" raises `Stop` as soon as it is recognised, before the sentence ends | `spoken_stop_fires_before_utterance_ends`, `barge_in_requires_addressing_in_wake_mode` |
| Own sounds are not heard | `SelfSoundGate::mute_for(len)` (clone it into the UI sound player) blocks utterance starts and floor learning; while the agent speaks aloud the trigger bar rises 8 dB | `own_sounds_do_not_trigger_...`, `quieter_echo_is_rejected_...` |
| Calibration (level, distance, soft/loud) | `Calibrator`: 2 s of room, 3 s of speech -> input gain, VAD thresholds, advice (too quiet, clipping, noisy room). Saved as JSON | `calibration_engine.rs` |
| Optional spoken replies | `Speaker` trait, `NullSpeaker` default, `OsSpeaker` (feature `tts`, Windows SAPI/WinRT via the `tts` crate) | compile-checked on Windows only |

## Using it from the app (adapter to the planned core)
```rust
let gate = SelfSoundGate::new();                  // give a clone to the sound player
let mut stt = WhisperStt::new(WhisperConfig::new("ggml-base.en.bin"))?; stt.warm_up()?;
let voice = fathom_voice::spawn(PipelineConfig::default(), stt, gate.clone());
let _mic = MicCapture::start(None, voice.audio_sender())?;   // keep alive, same thread
// hotkey down/up: voice.ptt_down() / voice.ptt_up()
// agent started/finished: voice.set_agent_state(AgentState::Working / Idle)
while let Ok(ev) = voice.events.recv() { match ev {
    VoiceEvent::Partial { stable, .. } => router.preview(&stable),   // Tier-0 may start on stable prefix
    VoiceEvent::Command { text }       => agent.submit(text),
    VoiceEvent::Interrupt | VoiceEvent::Stop => agent.cancel(),       // and release_all()
    _ => {} } }
```
Mapping: `Command.text` -> the same entry point as typed text; `Interrupt`/`Stop` -> the global kill path (`Platform::release_all`). The crate has no dependency on `fathom-core`, so it merges independently.

## Speech-to-text choice
- Baseline: **whisper.cpp via `whisper-rs` 0.16.0** (Unlicense; builds with cmake + C++, Windows needs MSVC build tools; feature `whisper-cuda` for the RTX cards). Chosen because it is the only option that is verified to build and is a one-line swap behind `Stt`.
- Moonshine (low-latency, streaming) is the likely upgrade: Moonshine v1 tiny's model card says MIT (verified); v2 streaming's licence is not verified yet, and there is no Rust binding wired up. It is a drop-in `Stt` implementation.
- Not chosen: Parakeet (needs ONNX runtime/NeMo export; not evaluated here).

## What was and was not tested
- Tested on Linux (cloud): all logic with synthetic speech-like audio, WAV round trip via `hound`, threaded engine. **These fixtures are synthetic, not recordings of a person.**
- `cargo check --target x86_64-pc-windows-gnu --features mic,tts --examples` passes (mic capture and OS TTS compile for Windows).
- **Not run:** real microphone, real Whisper transcription (the model download host is blocked from the cloud box, so Whisper latency is **not measured**), Windows runtime, wake-word accuracy on real voices, GPU build.
- Run these on the PC (needs a `ggml-*.bin` model from the whisper.cpp model page):
  1. `cargo run -p fathom-voice --features mic --example probe -- devices` / `meter` / `calibrate cal.json`
  2. `cargo run --release -p fathom-voice --features whisper --example bench_stt -- MODEL.bin clip.wav` (prints ms per 1-5 s of audio)
  3. `cargo run --release -p fathom-voice --features mic,whisper --example listen -- MODEL.bin wake cal.json`
- Known limits: no acoustic echo cancellation (only the 8 dB raise and the gate); wake phrase must start the utterance; the wake check is on text so very noisy rooms can miss it; speaker identification is not included.
