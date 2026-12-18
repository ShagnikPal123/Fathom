# References

## macOS backend (M7)
| Source | License | What was used |
|---|---|---|
| [zicojiao/opendive](https://github.com/zicojiao/opendive) @ e6b7153 | MIT, (c) 2026 OpenDive contributors | `crates/fathom-platform-mac/src/safety.rs`: the risky-label verb list and word-boundary prefix rule, and the Return / Cmd+Delete risky-chord rule, ported from `Sources/DiveKit/Agent/ActionRisk.swift` (Swift to Rust, extended with "install", "log in", "sign in"). The key-name-table idea follows `Input/KeyMap.swift`; the table itself is rewritten from Apple's public `kVK_*` constants. OpenDive's KeyMap credits open-computer-use (MIT, iFurySt); no code from it is used here. |

OpenDive's MIT notice: permission to use, copy, modify and distribute is granted provided the copyright and permission notice are included; see its LICENSE.
