# References

What came from where. "Code adapted" means source was copied and ported (header notice kept in the file, license text in `THIRD_PARTY_LICENSES/`). "Idea only" means no code was copied.

Reference clones were read at the commits below.

## lymvista/DeskDive
- Repo: https://github.com/lymvista/DeskDive, commit `acabc64eae5a1fa4f80c84780b40e74deded82fe`
- License: MIT OR Apache-2.0 (used under MIT), Copyright (c) 2026 DeskDive contributors

| Fathom file | Upstream file | Status |
| --- | --- | --- |
| `crates/fathom-platform-win/src/dpi.rs` | `src/desktop/win32/gdi.rs` (`PhysicalPixels`) | Code adapted, ported to windows-sys 0.101 |
| `crates/fathom-platform-win/src/monitors.rs` | `src/desktop/win32.rs` (`collect_monitor`, `monitor_info`, `rect`) | Code adapted; stable ids and relative position are new |
| `crates/fathom-platform-win/src/capture.rs` | `src/desktop/win32/gdi.rs` (`Dib`, BitBlt capture) | Code adapted, reduced to the capture path; PNG writer is new |
| `crates/fathom-platform-win/src/input.rs` | `src/desktop/win32/input.rs` (`MARKER` dwExtraInfo tag, `absolute` virtual-desktop mapping, `virtual_key`, Unicode key pairs, low-level hook idea) | Code adapted, ported to windows-sys 0.101 (header notice in the file). New: idle wait (`GetLastInputInfo`), own-input tracking, cursor and foreground restore, abort-on-physical-input session, smooth cursor motion, click/drag/hold |

Idea only (no code copied): the observation-id stale fence (`Observation::id`, `ActError::Stale`) follows the design of DeskDive's `DesktopBackend`.

Release-all-inputs on cancel is implemented in `input.rs` (`release_everything`, `Session::release_all`) from the same idea.

Windows API signatures were ported from windows-sys 0.61 to 0.101. Example: `MONITORINFOF_PRIMARY` is imported from `Win32::UI::WindowsAndMessaging` in 0.101 (not `Gdi`).

## zicojiao/opendive
- Repo: https://github.com/zicojiao/opendive, commit `30ea89989b41eae3e79d24875b8fce691f993495`
- License: MIT, Copyright (c) 2026 OpenDive contributors
- Idea only: the risky-label check (`crates/fathom-core/src/risk.rs`, matched against the UI element name). Command batching is the `fathom act` JSON batch. No code copied.

## Freefall-Windows/Freefall-Windows
- Repo: https://github.com/Freefall-Windows/Freefall-Windows, commit `a58a42b2bfe5aaaca3c45aff38c56269e4bece70`
- License: MIT, Copyright (c) 2026 aq6bq1qt8mtm6y
- Idea only: mode names `dry-run` / `background` / `drive`. Nothing else is worth copying. No code copied.

## New in Fathom (not in any reference)
- UI Automation tree: one cached subtree request through the `uiautomation` crate (Apache-2.0).
- Elevated-process detection, DWM-cloaked window filtering, window-to-monitor mapping, outline formatting.

- Action layer (M2): UIA pattern actions, window messages, window move/snap with DWM frame compensation, app launcher (Start menu, PATH, App Paths, Store apps, files, folders, URLs), clipboard paste, fuzzy matching, monitor phrase resolver, key chord parser, risky-label gate. All written for Fathom.
- Sound effects (planned, feature 38): will be synthesized in-house, original, no sample libraries.

## Measured choices
- Screenshot: GDI BitBlt vs Windows.Graphics.Capture (`windows-capture` 2.0.1), one-shot capture of the 2560x1440 primary monitor, 10 runs each, this PC: GDI median 20.0 to 20.8 ms, WGC median 192.8 to 204.1 ms. GDI is kept. WGC was not added to the build. Known GDI limit: it captures what is composited on screen, so occluded windows show what covers them, and some protected or GPU-only surfaces can come back black. WGC can capture occluded windows; revisit if that matters.
## macOS backend (M7)
| Source | License | What was used |
|---|---|---|
| [zicojiao/opendive](https://github.com/zicojiao/opendive) @ e6b7153 | MIT, (c) 2026 OpenDive contributors | `crates/fathom-platform-mac/src/safety.rs`: the risky-label verb list and word-boundary prefix rule, and the Return / Cmd+Delete risky-chord rule, ported from `Sources/DiveKit/Agent/ActionRisk.swift` (Swift to Rust, extended with "install", "log in", "sign in"). The key-name-table idea follows `Input/KeyMap.swift`; the table itself is rewritten from Apple's public `kVK_*` constants. OpenDive's KeyMap credits open-computer-use (MIT, iFurySt); no code from it is used here. |

OpenDive's MIT notice: permission to use, copy, modify and distribute is granted provided the copyright and permission notice are included; see its LICENSE.
