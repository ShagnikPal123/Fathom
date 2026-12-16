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
| 10 | Phrase commands that run instantly with no big model ("open notes", "type hello", "scroll down") | M3 | NOT YET | |
| 11 | Instant, normal and deep effort modes | M3 | NOT YET | |
| 12 | Multi-step tasks across apps and files | M3 | NOT YET | |
| 13 | Verify the action worked | M3 | NOT YET | Foundation exists: every action result says which method ran and whether a post-condition was observed (`verified`). |
| 14 | Continue or edit an interrupted task | M3 | NOT YET | |
| 15 | Learns habits (local memory of phrases, apps, screens, corrections) | M3 | NOT YET | |
| 16 | Global hotkey | M4 | NOT YET | |
| 17 | Tray icon click opens it | M4 | NOT YET | |
| 18 | Floating status pill (click-through, excluded from capture) | M4 | NOT YET | |
| 19 | On-screen Stop button | M4 | NOT YET | |
| 20 | Global kill hotkey (default Ctrl+Alt+Esc) plus Esc twice | M4 | NOT YET | |
| 21 | User input takes priority (abort fallback input the instant the user moves the mouse or types) | M4 | BUILT | Simulated input waits for 1.5 s without physical input, then runs; low-level hooks stop it and release held keys the instant real input arrives. Seen live: a click sequence ended with `aborted: physical input detected; simulated input stopped and released` when the PC's user moved the mouse, and the cursor was left where the user put it. The global Esc/hotkey part comes in M4. |
| 22 | Always pause for review before send, delete, buy, install, credentials | M4 | BUILT | Basic gate only: a risky word in the element name (send, delete, remove, buy, pay, order, install, submit...) is refused with `approval required` (exit code 2) unless `--yes`. Tested: Delete and Send message buttons refused (nothing reached the app), and clicked once with `--yes`. Password fields are always refused for typing. Full permission prompts come in M4. |
| 23 | On-screen annotations (circle, arrow, label) and teach-me mode | M4 | NOT YET | |
| 24 | Drawn agent cursor | M4 | NOT YET | |
| 25 | Limit to one app or one display | M4 | NOT YET | |
| 26 | First-run setup window plus `fathom doctor` | M4 | NOT YET | |
| 27 | JSONL action log | M4 | NOT YET | |
| 28 | MCP server, Claude skill file, `fathom://` URL | M5 | NOT YET | |
| 29 | Voice input (local Whisper) | M6 | NOT YET | |
| 30 | Wake phrase ("Hey Fathom") plus push-to-talk | M6 | NOT YET | |
| 31 | Start acting while the user is still speaking | M6 | NOT YET | |
| 32 | Barge-in | M6 | NOT YET | |
| 33 | Spoken replies (local Windows speech synthesis) | M6 | NOT YET | |
| 34 | Switch between voice and typing in one session | M6 | NOT YET | |
| 35 | Mic calibration | M6 | NOT YET | |
| 36 | Mac | M7 | NOT YET | |
| 37 | Steer it from your phone | M5 | NOT YET | Off by default. Fathom serves a small authenticated local web page plus the MCP HTTP endpoint on the LAN. A phone browser pairs with a one-time code (a QR in the setup window later), can send a task, see status, and press Stop or kill. Outside the home network it works through a tunnel the user already owns (Tailscale or Cloudflare Tunnel); Fathom hosts no service. It must use TLS or a pairing token that never travels in a URL, and stay disabled until the user turns it on. |
| 38 | Subtle sound effects | M4 | NOT YET | Smooth, quiet, pleasant sounds, nothing harsh. Cues: start listening, understood/started, task finished, needs your approval, stopped/killed, error. Made in-house (synthesized soft tones with gentle attack and release, short, no sample libraries) by a small script or at build time and embedded in the binary; recorded as original in `docs/REFERENCES.md`. Playback through a Rust audio crate verified against crates.io (rodio or cpal: current version and license checked first). Setup window: master volume, per-cue on/off, global off switch, default volume low. An optional soft ambient tone while Fathom works is opt-in and off by default. Sounds must not be picked up as the user's voice (mic gating or ignoring Fathom's own output in voice mode, M6). |

## Known limits found while testing M2

- **Apps that take focus on UI changes** (Notepad, Calculator, WinForms): the change goes through UIA without moving the cursor, but the app activates its own window. Fathom restores the previous foreground window and says so in the result. Calculator's first `invoke` in one run could not be given focus back (Windows refused the foreground change); later ones were fine.
- **Posted key and wheel messages** are only a hint: apps built on XAML or Chromium may ignore them, and the result is marked `verified=false`.
- **Elevated (admin) windows**: observe, type, click, press, focus and move all return an `elevated` error (exit code 3). Tested against an admin Notepad that was already open.
- **Idle wait across separate CLI processes**: Windows counts injected input as activity, so Fathom tracks its own last input inside one process. Two separate `fathom` runs back to back wait for the idle period again (a persistent app avoids this).
