# M4 status (paused by Shagnik)

## Done (committed locally, nothing pushed)
- Safety core (fathom-core `safety.rs`, `actlog.rs`): kill switch (checked in agent loop, input sessions, platform act), app/display scope (`--only-app`, `--only-display`; refuses with `out_of_scope`), approval gate (only a registered on-screen `Approver` can approve; the `--yes` flag is gone; Fathom's own windows are off limits to its actions; closing a window whose title starts with `*` needs approval), JSONL action log (typed/pasted text logged as length only).
- Tray app `fathom tray` (plain Win32, no GUI crate): hotkeys (open box default Ctrl+Alt+F, falls back to other chords when taken; kill Ctrl+Alt+Esc), tray icon + menu, status pill and Stop button (topmost, excluded from capture with SetWindowDisplayAffinity), input box, Esc-twice hook, approval prompt, soft synthesized sound cues (`sound.rs`), loopback IPC so `fathom do/act/...` run inside the tray (`--local` to bypass), `fathom stop`, `fathom doctor`.
- Live checks so far (not yet written into FEATURES.md): `fathom doctor` runs; Ctrl+Alt+F (injected with keybd_event) opened the box; typing into the box works; Esc closes it; `fathom do "open calculator"` through the tray ran (522 ms) and wrote task/act/finished lines to the log.
- Ctrl+Alt+Space is taken by another program on this PC (likely Claude desktop), so the default is Ctrl+Alt+F.

## Half-done / known bugs
- Pressing Enter in the input box hides it but does not start the task (the IPC path works). Trace showed the edit control not getting the Enter key-down; check `edit_proc` subclassing in `tray.rs`.
- Fixed this session: tray crash (DrawTextW with an empty string read a dangling pointer).
- Trace code in `tray.rs` (env `FATHOM_TRACE`) can be removed.

## Not started / not tested
Tests on this PC for: kill hotkey stopping a long action mid-way and releasing held keys, Esc-twice, Stop click, tray menu items, pill excluded from `fathom observe` screenshot (pixel compare), approval prompt on a Delete click, scope refusal, sounds (cannot hear them), JSONL lines (partly seen). Features 23 (annotations/teach-me), 24 (agent cursor), 25 partly (scope done, no UI), 26 setup window (Slint licence not yet read), ModelRouter/named model slots. STEP A (in-process llama CUDA) not done.

## Tools installed
None. LLVM/CMake/CUDA were not installed: the only approval text I can see from Shagnik is "it should be good" without the question it answers, so I did not install anything.

## Resume
```
cd C:\Users\shagn\Downloads\Fathom\.claude\worktrees\agitated-aryabhata-709ea9
cargo build --release
$env:FATHOM_HOME="<scratch folder>"
.\target\release\fathom.exe tray        # start tray
.\target\release\fathom.exe doctor
.\target\release\fathom.exe stop        # stop tray work
```
Core API for other threads: docs/CORE-API.md. Bundle (no push): `git bundle create %TEMP%\fathom.bundle main..claude/agitated-aryabhata-709ea9`.
