# Status: what is really tested

Written from what was actually run on the Windows PC (RTX 5070 Ti, 2 monitors) on 2026-12-18.
"Tested" means I ran it there. "Built only" means it compiles and has unit tests but was not exercised live.

## Tested on the PC
- Build, `cargo test --workspace`, `cargo fmt --check`, `clippy --all-targets -D warnings` (default features and `--features voice`) on Rust 1.100.1.
- Tray app: starts, hotkeys (Ctrl+Alt+F ask bar, Ctrl+Alt+Esc kill), pill, approval pill (Deny clicked: blocks the action), Stop button click, Esc twice, `fathom stop` each end a running task.
- Typed requests through the tray: "open calculator", "type hello in notepad", "open notepad and type hello" (text read back from Notepad through UI Automation), free-form request through the local model.
- Tier 0 (no model) end-to-end timings via the CLI, tray running: "open notepad" 276 ms, "type hello world" 291 ms, "new tab" 36-52 ms (Ctrl+N in Notepad, tab count 3 -> 4; Ctrl+T elsewhere), "type" of 200 characters 64 ms (one UI Automation value write, 6 ms inside).
- Local model: auto-found llama-server + Qwen3.5-4B (no config needed); a model task takes about 2.5-4 s.
- Setup window shows once on first run (fresh FATHOM_HOME: first launch yes, second no) and again only from the tray menu.
- Hold-to-talk hotkey (Ctrl+Alt+V): pill appears while held and clears after release (no speech given, so no command).
- Whisper base.en on CPU transcribes a synthesized "Hey Fathom, open calculator" correctly, about 1.1 s per decode.

## Built only, NOT verified with a real person
- Voice with a real voice: wake phrase, push-to-talk commands, spoken stop, mic level meter and the setup "Test mic", calibration quality. The default mic here is the DualSense headset, not necessarily the one used for speaking.
- Act while speaking (command rules): a rule matched on two consecutive stable partial transcripts starts immediately and the final command is not repeated. Logic is in `voice.rs`; never run with live speech. Not done: live word-by-word dictation into the focused field.
- Setup voice page rendering on the real screen (only the preview renderer was used for layout), mic selection and wake toggle clicks.
- Allow click on the approval pill; the first-run setup flow beyond the first launch.

## Not done or not tested at all
- MCP server called end to end from Claude Code / Claude desktop (crate has protocol tests only).
- Phone steering page on a real phone.
- macOS backend (compiles in CI, never run on a Mac).
- Spoken replies (TTS) and barge-in with a real speaker.
- Annotations / "teach me", agent cursor, ModelRouter scorer and escalation (only the Tier 0 rules and the single local model are live), in-process llama (llama-server child process is used), CUDA whisper (CPU only).
- Compact/click-through pill sizing on a 1440p display was not re-checked after the redesign.
- Habit memory: unit tests only.

## Live dictation (tested with a synthesized voice, not a human)
- Windows SAPI spoke a 15-word sentence into a 16 kHz wav; `FATHOM_VOICE_TEST_WAV` feeds it to the voice engine at real-time speed as a held push-to-talk, with Notepad focused. Text is read back through UI Automation with timestamps.
- Two runs: words appeared in chunks of 3-5 about every 1.1 s while the sentence played (first words 2.7-3.4 s after the audio started), the final pass finished 2.1 s after release. Final text: run 1 exact except "Finance" capitalised (14/15 words match the script, none lost); run 2 mis-heard "finance" as "5NN's" (13/15). That is base.en on a robotic voice; a human voice is unmeasured.
- Lag is set by the Whisper decode (~1.1 s on CPU per partial), not by typing (one SendInput batch). A GPU Whisper build would cut it.
- Dictation is skipped when the first words are a command verb or match a rule, in Fathom's own windows, while killed, and in classic password boxes. Modern/web password fields are not detected. Elevated windows ignore injected input.

## Install and launch
- `%LOCALAPPDATA%\Fathom\fathom.exe` (voice build) with `Fathom.vbs` (hidden launcher) and "Fathom" shortcuts on the Desktop and Start menu. Launching twice leaves one tray; launching the shortcut starts it (checked). No Start-with-Windows toggle yet.

## PR 15 checks (annotations, cursor, teach, fathom://)
- Merged into this branch; builds, fmt, clippy and tests pass.
- `fathom annotate circle/arrow` ran but exit 1 ("nothing observed yet: observe first") when called as a fresh CLI call: not working end to end. `--teach`, glide cursor and `fathom register-url` were NOT run.