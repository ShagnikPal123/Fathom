# macOS backend (M7): `fathom-platform-mac`

**Status: written and type-checked, never run.** No Mac was available. See "What was and was not verified".

## How each trait method maps to macOS

| Platform call | macOS API | Moves your cursor / steals focus? |
|---|---|---|
| `observe` tree | `AXUIElement` (`AXChildren`, `AXRole`, `AXTitle`, `AXValue`, `AXPosition`/`AXSize`) via `objc2-application-services` | No |
| `observe` screenshot | ScreenCaptureKit `SCScreenshotManager` via `screencapturekit` 12 (macOS 14+) | No |
| `observe` monitors | `CGGetActiveDisplayList`, `CGDisplayBounds`, `CGDisplayIsMain` | No |
| `Invoke` / `Toggle` | `AXPress` | No |
| `SetValue` | set `AXValue` (refused on `AXSecureTextField`) | No |
| `ScrollIntoView` | `AXScrollToVisible` | No |
| `MoveWindow` | set `AXPosition` + `AXSize` | No |
| `FocusWindow` | `AXRaise`, `AXMain`, app `AXFrontmost` | Yes, by request |
| `Key`, `Type`, `Scroll` | `CGEvent` posted to the app's pid (`CGEventPostToPid`) | No cursor move; some apps ignore background events |
| `Click`, `Drag` | `CGEvent` mouse at session tap, cursor saved and restored | **Yes.** Only when the user was idle 0.6 s; aborts if input is detected |
| `release_all` | mouse-up and modifier key-ups, sets stop flag | n/a |

`ActResult.method` says which tier ran (`Accessibility`, `PidEvent`, `SimulatedInput`).

## macOS limits (named, not hidden)
- **Accessibility permission** (Privacy & Security > Accessibility) is required for everything except screenshots. Without it every call returns `AccessibilityNotTrusted`.
- **Screen Recording permission** is required for screenshots (`ScreenRecordingDenied`). macOS 14+ for the screenshot API.
- **Secure text fields** (password boxes) and **secure event input** (active while a password field is focused) block synthetic key events system-wide. Fathom never reads or writes secure fields and reports `SecureField`.
- **Sandboxed / Electron / Chromium apps** often expose a thin AX tree. Chromium needs `AXManualAccessibility` set on the app element; not done yet.
- **Games, custom-drawn UIs, and some Catalyst apps** have no usable tree: fall back to screenshot + `Click`, which is the only tier that touches the real cursor.
- **Pid-targeted key events** are not honoured by every app; if a keystroke has no effect the model must verify from the next observation.
- **Coordinates:** AX and CoreGraphics share one global space (points, origin top-left of the primary display, y down). Screenshots are in pixels; divide by `Monitor.scale`.

## What was and was not verified
Verified on Linux (cloud box):
- `cargo check` and `cargo clippy -D warnings` for `aarch64-apple-darwin` (all targets). For the ScreenCaptureKit feature this needs `DOCS_RS=1`, which makes the Swift bridge build script stub itself out, because the Linux box has no Swift toolchain or macOS SDK.
- Unit tests for the host-independent parts (key table, risk checks): pass.

**Not verified:** linking, running, any AX call, any CGEvent, any screenshot, permissions flow, and the exact behaviour of the objc2/AX bindings at runtime. `.github/workflows/mac.yml` builds, tests and lints on a real `macos-14` runner, which will be the first real compile with the Swift bridge; it still cannot grant Accessibility, so no end-to-end test runs in CI.

First thing to do on a Mac: `cargo run -p fathom-platform-mac --example observe` (grant your terminal Accessibility first) and compare the printed outline to Accessibility Inspector.

## Integration
`src/types.rs` is a local copy of the PLAN.md section 6 types because `fathom-core` (M1-M4) was not available. When core lands, replace it with `pub use fathom_core::...` and adjust field names in `mac.rs`. Nothing else needs to change.

## Crates (checked on crates.io 2026-12-17)
`objc2` 0.6.5, `objc2-application-services` / `objc2-core-graphics` / `objc2-app-kit` / `objc2-core-foundation` 0.3.2, `screencapturekit` 12.0.2 (optional `capture` feature).
