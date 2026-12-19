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
## Model side: parallel verifier, Qwen4 backup, comprehension (unit-tested only, NOT run on the PC)

Done (fathom-core + fathom-brain, 79 + 17 tests, fmt/clippy clean on Linux):
- `parallel.rs`: fast model and backup race each step. First valid action wins; a fast done/fail is checked by the backup; if both disagree the backup wins; a late disagreement undoes (Ctrl+Z, toggle, restore) and redoes with the backup's answer; irreversible actions are never undone. Backup loads only when a real task needs a model and idle-unloads.
- `catalog.rs`: Qwen3.5 2B/4B/9B, Qwen4-35B-A3B (backup), Gemma 4 E4B, with lean flags (`--load-mode mmap --lazy-mode on -ot per_layer_token_embd=CPU --n-cpu-moe 20 --moe-cache-mib 2048`, `--ple <engram file>`). Flags the installed llama-server doesn't list are dropped automatically.
- Config: `backup.model`, `backup.mode` (off|race, default race), `backup.args`, `backup.idle_secs`; env `FATHOM_BACKUP_MODEL`, `FATHOM_BACKUP_MODE`. Backup is auto-discovered in the models folder (Qwen4, then Qwen3.5 9B, then Gemma 4 E4B).
- Comprehension: "don't X, instead Y" and "no wait / actually / scratch that" keep only the last live instruction; "random numbers/digits/letters/words" generate real values; prompt rules treat "random/any/whatever" as "pick one yourself".

Remaining plan:
1. PC thread: test in Notepad "don't type, instead write random numbers", "open notes, no wait, open calculator", "click a random game"; put a Qwen3.5 9B or Qwen4 GGUF in the models folder and check `llama-server-backup.log` and the `[fast]`/`[backup]` tags in step logs. Confirm the installed llama-server supports Qwen4 flags (b13385 unverified).
2. Answer path (not built): router sends questions to rules/tools for time and math, a small thinking budget model for the rest; show in the pill, optional speech. Thinking scales with complexity; multi-step jobs like Google Calendar go through the browser UI with approvals. Needs a pill answer view and a TTS hook from the PC thread.
3. Closing-apps errors, pin-to-taskbar icon (app icon resource), and "hey fathom" wake-word sensitivity belong to the PC/voice thread.
4. Write docs/MODELS.md from the optimized-builds research (Unsloth UD-Q4_K_XL, imatrix, MTP draft ~1.3x, prompt cache first) and benchmark the backup race latency.


## Comprehension round (2026-12-19)
Done and tested on the PC:
- `intent.rs`: changes of mind ("open notes, actually no, open the calculator") and negations ("don't type, instead write random numbers") are reduced to the final instruction before rules or the model see them. 25-phrasing table test passes (offline, no model). Not measured: a model-in-the-loop pass rate before/after.
- "write N random numbers/digits" generates them locally and types them: ran through the tray into Notepad, numbers appeared. "click a random <noun>" observes, filters clickable items, picks with an RNG and clicks: ran in Calculator (picks differed across runs).
- A new `do` request while one runs now stops the old one first (supersede); not run against a real mid-task change of mind.
- Live dictation no longer types instructions (don't/instead/random numbers, command verbs) and erases text already typed if such words arrive later; unit tested only, not with a real voice.
- "close/quit/exit/minimize/maximize/restore <app>" is now a Tier-0 rule (no model). `close calculator` returned ok in 77 ms, but a Calculator window was still found afterwards, so closing is NOT confirmed working. Unsaved-changes dialogs: Notepad's `*` title asks approval first (Allow click never tested); otherwise a still-open window is reported as "probably asking to save", never discarded. Explorer window and Edge tab (Ctrl+W) closing not tested.
- System prompt now tells the model about corrections, negations and "random".

NOT done (no budget): embedded .ico / AppUserModelID / taskbar pin (the exe still has no icon resource); wake-phrase fuzzy variants, pre-roll buffer, VAD/AGC tuning and GPU Whisper (CPU base.en only; no word-accuracy-vs-noise numbers); integrating the parallel verifier / Qwen model-race thread; answering questions like "what's the time" or "4*4" and Google Calendar tasks; model-based comprehension eval.
