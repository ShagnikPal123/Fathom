# Features

Every feature below must be built and tested on a real PC. None is dropped because it is hard: if Windows cannot do something, the exact blocker is named and the closest working alternative ships.

Status: **NOT YET** (not built), **BUILT** (code exists, not fully tested), **TESTED** (run on a real Windows 11 PC, result recorded).

Test PC for all results: Windows 11, 2 monitors (2560x1440 at 125% primary, 1920x1080 at 100% to its right), release build of `fathom`.

| # | Feature | Milestone | Status | Recorded test result |
| --- | --- | --- | --- | --- |
| 1 | Click, double click, right click, middle click | M2 | TESTED | UIA Invoke on Calculator buttons 7 + 8 = 15 (2.7 to 19 ms each, cursor and focus untouched). Real-cursor clicks on a test window: Left, Right, Middle and `--count 2` all arrived (`MOUSECLICK Left/Right/Middle`, `MOUSEDOUBLECLICK Left` in the app's log). Elements with no UIA pattern fall back to a simulated click and restore the cursor. |
| 2 | Type text and key chords | M2 | TESTED | `fathom type hello` into Notepad via UIA ValuePattern: 15.6 ms, real cursor did not move, foreground kept on the other window (Notepad grabs focus itself on a text change; Fathom puts it back and says so). Simulated keystrokes (`--force-input`) arrive as Unicode keys. `ctrl+shift+s` arrived as one chord; plain `enter` posted to a background window arrived without taking focus. Limit: a posted key to apps that ignore posted messages (most XAML/Chromium apps) is not verifiable; use a chord (real input) there. |
| 3 | Scroll | M2 | TESTED | UIA ScrollPattern: File Explorer Items View 0% to 45.8% and back (85 ms, 55 ms); WinForms list 0% to 22.7% (23 ms). Fallbacks (posted WM_MOUSEWHEEL, real wheel) are built but not exercised: both test targets had a ScrollPattern. |
| 4 | Drag and drop (real cursor only when the user is idle; restored after) | M2 | TESTED | Real File Explorer drag: `moveme.txt` dragged onto the `dest` folder and the file moved (checked on disk). Drag gesture on a test canvas: button down, 20+ motion events, up. Cursor restored to its original position afterwards. |
| 5 | Press-and-hold and release | M2 | TESTED | `fathom hold shift` in one process, `fathom press a` in another (app saw `A` with the Shift modifier), `fathom unhold shift` in a third (`KEYUP ShiftKey`). `fathom release` sends a key-up for every modifier and button (panic button). |
| 6 | Open apps, files, folders, URLs | M2 | TESTED | `open notepad` 143 ms; `open calculator` (Store app) 1.5 s via the Store app list; `open <folder>` opens Explorer; `open <file.txt>` opened as a tab in the existing Notepad window and was detected (310 ms); `open https://example.com` opened Chrome with the page loaded ("Example Domain"). |
| 7 | Focus, move and snap windows to a monitor | M2 | TESTED | `move 0x1b006f2 --monitor "second screen" --side left`: wanted 960x1032 at (2560,130), got exactly that, and `windows` reported monitor 2. Right half, full, and back to the primary left half also matched. "left monitor" resolves to the physically leftmost one (the primary on this PC). |
| 8 | Clipboard paste | M2 | TESTED | `paste` into a text box: WM_PASTE path (5 ms, value read back) and Ctrl+V path (`--force-input`, 390 ms, value read back). The clipboard's previous text was restored both times. Limit: non-text clipboard content (an image, files) cannot be restored and the result says so. |
| 9 | Adjustable pointer speed (real-cursor fallback only) | M2 | TESTED | `--pointer-ms 800`: sampled cursor path shows an eased glide of about 50 steps over 800 ms to the target, a click, then a jump back to the original position. Default is an instant jump. |
| 10 | Phrase commands that run instantly with no big model ("open notes", "type hello", "scroll down") | M3 | WORKS | Tier 0 (`fathom do`): polite forms ("hey fathom, could you open notes please") handled. Parse 0.01 ms; end to end: key chord 16 ms, focus window 0.8 ms, type 65 ms, move to monitor 40-100 ms, open app 190-860 ms (app start time). Bench: 7/7 Tier-0 tasks pass. `write ...` is deliberately not parsed (could type the wrong thing); "type the word X into the editor" goes to the model. |
| 11 | Instant, normal and deep effort modes | M3 | PARTLY | `--effort instant/normal/deep` sets steps (1/12/30), outline size and thinking. Instant and normal were run; deep was not run live. |
| 12 | Multi-step tasks across apps and files | M3 | PARTLY | Observe, plan, act, verify loop with max steps, repeat guard (stops on the 4th identical action, seen live with Qwen 2B), cancel flag, fatal stops (elevated, approval, user activity). Local models do single-window tasks well; multi-app tasks were not benchmarked. |
| 13 | Verify the action worked | M3 | WORKS | Outline digest before/after each action sets `changed`, shown per step. Weakness seen live: small models repeat an action that already worked, so the repeat guard ends the run instead of a clean "done". |
| 14 | Continue or edit an interrupted task | M3 | PARTLY | State saved before/after each action; `fathom continue` resumed a saved task from step 6. A mid-action kill was not reproduced live (the run finished before the kill); that path is covered by a unit test only. |
| 15 | Learns habits (local memory of phrases, apps, screens, corrections) | M3 | WORKS | After 3 uses a phrase becomes an instant habit (checked live). `memory show / forget / export / teach` work. Typed text and screen content are never stored. |
| 16 | Global hotkey | M4 | TESTED | Ctrl+Alt+F opens the ask box on the PC (Ctrl+Alt+Space is taken by another app there, so it falls back). |
| 17 | Tray icon click opens it | M4 | BUILT | Tray icon and menu exist; click-to-open not checked by hand. |
| 18 | Floating status pill (click-through, excluded from capture) | M4 | TESTED | Pill shows Working/Done/Stopped/Approval on the PC; the pixel-compare check that it is absent from `fathom observe` screenshots was not done. |
| 19 | On-screen Stop button | M4 | TESTED | Stop button ended a running task on the PC. |
| 20 | Global kill hotkey (default Ctrl+Alt+Esc) plus Esc twice | M4 | TESTED | Ctrl+Alt+Esc and Esc twice stopped a task on the PC. |
| 21 | User input takes priority (abort fallback input the instant the user moves the mouse or types) | M4 | BUILT | Simulated input waits for 1.5 s without physical input, then runs; low-level hooks stop it and release held keys the instant real input arrives. Seen live: a click sequence ended with `aborted: physical input detected; simulated input stopped and released` when the PC's user moved the mouse, and the cursor was left where the user put it. The global Esc/hotkey part comes in M4. |
| 22 | Always pause for review before send, delete, buy, install, credentials | M4 | BUILT | Approval prompt (Allow/Deny) on the pill; Deny was tested on the PC, Allow was not. |
| 23 | On-screen annotations (circle, arrow, label) and teach-me mode | M4 | BUILT | `fathom annotate circle|arrow|label`, the `annotate` action (also through MCP `fathom_act`) and `--teach` (points at the element instead of clicking). Drawing is unit-tested and previewed as PNG on Linux; the click-through window code compiles for Windows but has not been run on the PC yet. |
| 24 | Drawn agent cursor | M4 | BUILT | The drawn cursor glides to every element Fathom works on (no real pointer movement). Same status as 23: compiles for Windows, not yet seen on the PC. |
| 25 | Limit to one app or one display | M4 | BUILT | `--only-app` / `--only-display` refuse with `out_of_scope`; not re-tested after M4. |
| 26 | First-run setup window plus `fathom doctor` | M4 | BUILT | `fathom doctor` ran on the PC; setup window exists and is being fixed by the PC thread. |
| 27 | JSONL action log | M4 | TESTED | JSONL log (`task`, `act`, `finish`, `approval` lines) written on the PC and readable from the tray menu. |
| 28 | MCP server, Claude skill file, `fathom://` URL | M5 | BUILT | MCP server (stdio and HTTP) covered by protocol tests in CI, skill file in `crates/fathom-mcp/skill`. `fathom://do?task=...` links parse (unit-tested); `fathom register-url` writes the HKCU registry keys and has not been run on the PC yet. |
| 29 | Voice input (local Whisper) | M6 | BUILT | Local Whisper pipeline in `fathom-voice`; real microphone not yet verified end to end. |
| 30 | Wake phrase ("Hey Fathom") plus push-to-talk | M6 | BUILT | Wake phrase and push-to-talk code exist; not verified with a real voice. |
| 31 | Start acting while the user is still speaking | M6 | BUILT | Streaming partial transcripts feed the agent; owned by the PC thread, not verified with a real voice. |
| 32 | Barge-in | M6 | BUILT | Barge-in code exists; not verified with a real voice. |
| 33 | Spoken replies (local Windows speech synthesis) | M6 | BUILT | Windows speech synthesis wired; not verified by ear. |
| 34 | Switch between voice and typing in one session | M6 | BUILT | Voice and typing share one session; not verified live. |
| 35 | Mic calibration | M6 | BUILT | Calibration code exists; not run with a real mic. |
| 36 | Mac | M7 | BUILT | Mac backend compiles in CI-less review only; never run on a real Mac. |
| 37 | Steer it from your phone | M5 | BUILT | Off by default. Fathom serves a small authenticated local web page plus the MCP HTTP endpoint on the LAN. A phone browser pairs with a one-time code (a QR in the setup window later), can send a task, see status, and press Stop or kill. Outside the home network it works through a tunnel the user already owns (Tailscale or Cloudflare Tunnel); Fathom hosts no service. It must use TLS or a pairing token that never travels in a URL, and stay disabled until the user turns it on. Phone page and pairing are covered by tests in `fathom-mcp/tests/phone.rs`; not tried from a real phone. |
| 38 | Subtle sound effects | M4 | BUILT | Smooth, quiet, pleasant sounds, nothing harsh. Cues: start listening, understood/started, task finished, needs your approval, stopped/killed, error. Made in-house (synthesized soft tones with gentle attack and release, short, no sample libraries) by a small script or at build time and embedded in the binary; recorded as original in `docs/REFERENCES.md`. Playback through a Rust audio crate verified against crates.io (rodio or cpal: current version and license checked first). Setup window: master volume, per-cue on/off, global off switch, default volume low. An optional soft ambient tone while Fathom works is opt-in and off by default. Sounds must not be picked up as the user's voice (mic gating or ignoring Fathom's own output in voice mode, M6). Synthesized cues exist; nobody has listened to them yet. |

## Known limits found while testing M2

- **Apps that take focus on UI changes** (Notepad, Calculator, WinForms): the change goes through UIA without moving the cursor, but the app activates its own window. Fathom restores the previous foreground window and says so in the result. Calculator's first `invoke` in one run could not be given focus back (Windows refused the foreground change); later ones were fine.
- **Posted key and wheel messages** are only a hint: apps built on XAML or Chromium may ignore them, and the result is marked `verified=false`.
- **Elevated (admin) windows**: observe, type, click, press, focus and move all return an `elevated` error (exit code 3). Tested against an admin Notepad that was already open.
- **Idle wait across separate CLI processes**: Windows counts injected input as activity, so Fathom tracks its own last input inside one process. Two separate `fathom` runs back to back wait for the idle period again (a persistent app avoids this).

## M3 measurements (this PC: RTX 5070 Ti, Windows 11)

**App discovery** (Start menu, App Paths, Uninstall keys, UWP, install folders; cached in `%LOCALAPPDATA%\Fathom\apps.json`): 404 entries / 237 names. Build 1.7-2.2 s (background refresh, 24 h cache). Cached load 0.4 ms, match 1.5-2 ms.
Exact names are not required: `open crate` 374 ms, `open cratee` (typo) 194 ms, `open argus` 864 ms, `open snipping tool` 497 ms, `calculater` resolves to Calculator. "open my music app" is **not** guessed: the only hit is Media Player via a keyword, so it asks (non-interactive: exit 6 with a `fathom memory teach` hint). Teaching "my tunes" -> Crate worked. Snipping Tool was driven by UIA (`New screenshot` invoke worked and the overlay opened; the capture overlay has no UIA window, so I sent Esc and then killed the process by pid).

**Local brain**: llama.cpp through a `llama-server` subprocess (job-object tied to Fathom's lifetime, background load, idle unload). In-process `llama-cpp-2` 0.1.161 could not be built here: `failed to run custom build command for llama-cpp-sys-2` (bindgen panic: no libclang, no cmake or CUDA toolkit on PATH). Live Claude call: **not tested** (no `ANTHROPIC_API_KEY` on this PC); the Anthropic request/response shape is tested against a local mock server only.

**`fathom bench`** (15 tasks, Normal effort, max 6 steps, CUDA, warm)

| Model | Passed | Median model step |
|---|---|---|
| Gemma 4 E4B Q4_K_M | 12/15 | 321 ms |
| Qwen3.5 4B Q4_K_M | 11/15 | 268 ms |
| Qwen3.5 2B Q4_K_M | 10/15 | 155 ms |
| Tier 0 phrases (no model) | 7/7 | 1-100 ms |

The first step of a task is slower (prompt processing; 1.3-3.7 s for the first call after a model load). Failures: "calculator 7 + 8" and "close Calculator" failed for all three models; scroll and "move to second screen" looped for the 4B; the 2B often repeats an action that already worked. These are small-model limits and are not hidden. The Gemma 4 licence is not confirmed, so it is not a default.