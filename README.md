# Fathom
Fathom, a background computer-use agent written in Rust. Speak or type, and it operates your PC, Windows first, Mac second. Works from below, and plugs into Claude through MCP.

## Status: M2 (observe and act from the CLI)

`fathom` prints what is on screen (monitors, windows, the UI Automation tree, screenshots) and acts on it. Actions try quiet methods first: UI Automation patterns, then window messages, then window management, and only last real mouse and keyboard input. Real input waits until you have been idle for 1.5 s, restores your cursor and foreground window, and stops the moment you touch the mouse or keyboard. Every result says which method ran and whether the effect was observed. The feature list and test results are in [docs/FEATURES.md](docs/FEATURES.md).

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

## Acting

```powershell
fathom open notepad                    # app by fuzzy name, or a file, folder or URL
fathom type "hello" --window notepad   # UI Automation first; keystrokes only as a last resort
fathom click "Save" --window notepad   # ref number or element name; --button right, --count 2
fathom click --at 900,600              # screen point (real cursor, only when you are idle)
fathom drag "x1,y1" "x2,y2"            # points, refs or names
fathom hold shift ; fathom unhold shift
fathom press ctrl+s --window notepad
fathom paste "text" --window notepad   # clipboard text is restored afterwards
fathom scroll --window explorer --pages 3
fathom focus notepad
fathom move notepad --monitor "second screen" --side left
fathom window notepad close            # minimize | maximize | restore | close
fathom monitors --resolve "left monitor"
fathom act --file actions.json         # scripted: one action or {"window": "...", "actions": [...]}
```

`--window` takes a title substring or a window handle such as `0x1b006f2`. Add `--yes` to allow actions whose label looks risky (send, delete, buy, pay, install, submit...); without it they are refused with exit code 2. Elevated (admin) windows give exit code 3. `--pointer-ms 800` glides the real cursor instead of jumping.

Outline format: `[ref] Role 'name' =value [Patterns] disabled @x,y wxh`. Ref ids are stable within one observation only.

Limits: elevated (admin) windows are reported as `ELEVATED` and their tree is not read; minimized windows are not listed; apps without an accessibility tree return a sparse tree.

## Checks

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [docs/REFERENCES.md](docs/REFERENCES.md) for credits and licenses.
