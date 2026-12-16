# Fathom
Fathom, a background computer-use agent written in Rust. Speak or type, and it operates your PC, Windows first, Mac second. Works from below, and plugs into Claude through MCP.

## Status: M1 (read-only observation CLI)

`fathom` prints what is on screen: monitors, windows, the UI Automation tree of a window, and an optional screenshot. It takes no action on any window.

## Build and run (Windows)

Needs Rust 1.85+ (edition 2024).

```powershell
cargo build --release
.\target\release\fathom.exe monitors
.\target\release\fathom.exe windows
.\target\release\fathom.exe observe                      # foreground window
.\target\release\fathom.exe observe --window notepad --depth 8 --screenshot shot.png
.\target\release\fathom.exe observe --monitor 2 --screenshot m2.png --no-tree
.\target\release\fathom.exe observe --json
```

Outline format: `[ref] Role 'name' =value [Patterns] disabled @x,y wxh`. Ref ids are stable within one observation only.

Limits: elevated (admin) windows are reported as `ELEVATED` and their tree is not read; minimized windows are not listed; apps without an accessibility tree return a sparse tree.

## Checks

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [docs/REFERENCES.md](docs/REFERENCES.md) for credits and licenses.
