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

Ideas only, planned for later milestones (no code copied yet): observation-id / stale-fence design, release-all-inputs on cancel, `SendInput` `dwExtraInfo` marker (`src/desktop/win32/input.rs` was read, not used in M1).

Windows API signatures were ported from windows-sys 0.61 to 0.101. Example: `MONITORINFOF_PRIMARY` is imported from `Win32::UI::WindowsAndMessaging` in 0.101 (not `Gdi`).

## zicojiao/opendive
- Repo: https://github.com/zicojiao/opendive, commit `30ea89989b41eae3e79d24875b8fce691f993495`
- License: MIT, Copyright (c) 2026 OpenDive contributors
- Idea only: command batching and risky-label check (planned for M2+). No code copied.

## Freefall-Windows/Freefall-Windows
- Repo: https://github.com/Freefall-Windows/Freefall-Windows, commit `a58a42b2bfe5aaaca3c45aff38c56269e4bece70`
- License: MIT, Copyright (c) 2026 aq6bq1qt8mtm6y
- Idea only: mode names `dry-run` / `background` / `drive`. Nothing else is worth copying. No code copied.

## New in Fathom (not in any reference)
- UI Automation tree: one cached subtree request through the `uiautomation` crate (Apache-2.0).
- Elevated-process detection, DWM-cloaked window filtering, window-to-monitor mapping, outline formatting.

## Measured choices
- Screenshot: GDI BitBlt vs Windows.Graphics.Capture (`windows-capture` 2.0.1), one-shot capture of the 2560x1440 primary monitor, 10 runs each, this PC: GDI median 20.0 to 20.8 ms, WGC median 192.8 to 204.1 ms. GDI is kept. WGC was not added to the build. Known GDI limit: it captures what is composited on screen, so occluded windows show what covers them, and some protected or GPU-only surfaces can come back black. WGC can capture occluded windows; revisit if that matters.
