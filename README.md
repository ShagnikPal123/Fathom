<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <img src="assets/hero-light.svg" alt="Fathom: your PC, handled from below" width="100%">
  </picture>
</p>

<p align="center">
  <b>Fathom</b> is a quiet, open-source agent for Windows that clicks, types, opens and arranges things for you.<br>
  Say it or type it. It works under your apps, so your mouse and focus stay yours.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/built%20with-Rust-5ad1e6?style=flat-square&labelColor=06182a">
  <img alt="Windows first, Mac second" src="https://img.shields.io/badge/Windows%20first-Mac%20second-5ad1e6?style=flat-square&labelColor=06182a">
  <img alt="MIT license" src="https://img.shields.io/badge/license-MIT-5ad1e6?style=flat-square&labelColor=06182a">
  <img alt="Local AI by default" src="https://img.shields.io/badge/AI-local%20by%20default-5ad1e6?style=flat-square&labelColor=06182a">
</p>

> **Status, plainly:** Fathom is early. The core (screen reading, acting, the small-task fast path and a local model) is built and timed on a Windows dev PC. The tray app, safety layer, voice, MCP server and Mac port are still being built. Every claim below is labelled **Measured**, **Building** or **Planned**. Nothing here is a mock-up of a result we have not seen.

## What it does

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/highlights-dark.svg">
    <img src="assets/highlights-light.svg" alt="Nine Fathom highlights, each labelled measured, building or planned" width="100%">
  </picture>
</p>

## A look at it

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/concept-mock-dark.svg">
    <img src="assets/concept-mock-light.svg" alt="Concept mock of Fathom's floating status pill and command box over Notepad" width="100%">
  </picture>
</p>

The picture above is a **concept mock**, not a screenshot. Real screenshots and GIFs go here as soon as the tray app runs (the shot list is in [docs/MEDIA-PLAN.md](docs/MEDIA-PLAN.md)).

## Fast, with numbers

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/speed-dark.svg">
    <img src="assets/speed-light.svg" alt="Measured latencies: 0.01 ms rule parse, 16 ms typing, 66 to 128 ms screen read, 194 ms app launch, 155 to 460 ms local AI step" width="100%">
  </picture>
</p>

All numbers come from one Windows desktop (Ryzen 7 7800X3D, RTX 5070 Ti). Your PC will differ, and Fathom is designed to scale down to smaller models on weaker machines.

## It works from below

Most computer-use agents take over your screen. Fathom starts from the gentlest tool and only goes lower when it must.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/how-it-works-dark.svg">
    <img src="assets/how-it-works-light.svg" alt="Four rungs: UI Automation, window messages, window control, simulated input. Only the last uses your cursor." width="100%">
  </picture>
</p>

Windows has one system cursor and one keyboard focus, so a truly separate second mouse does not exist. Fathom's answer is to act through UI Automation and window messages wherever it can, draw a clearly labelled agent cursor so you can see where it is looking, and use real input only as a last resort. Known limits (admin windows, secure desktop, games and custom-drawn apps) are reported out loud instead of guessed around.

## The cheapest brain that can do the job

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brain-dark.svg">
    <img src="assets/brain-light.svg" alt="Three tiers: rules with no model, a small local model kept warm, and a bigger local or optional Claude model" width="100%">
  </picture>
</p>

Simple requests never wake a model. Free-form ones go to a small local model that stays warm in memory. Only long, multi-app tasks reach a bigger brain. Fathom sends the model a compact text outline of the screen rather than a screenshot, which keeps every step small. Design notes: [docs/ROUTER-DESIGN.md](docs/ROUTER-DESIGN.md) and [docs/LOCAL-AI-RESEARCH.md](docs/LOCAL-AI-RESEARCH.md).

## Safety is a feature, not a footnote

| | Status |
|---|---|
| Asks before send, delete, buy, install or entering credentials | Building |
| One global hotkey stops everything and releases all held input | Building |
| Your mouse or keyboard input always wins over the agent | Building |
| Local action log of every step, on your disk | Building |
| Limit Fathom to one app or one display | Building |

## Works with Claude, never needs it

Fathom runs on a local model by default: no account and no API key. Claude is an optional plug-in behind the same interface. A built-in MCP server (observe, act, task, status, stop, resume) is **Building**: the crate is written and tested against a mock backend, and still needs wiring to the Windows app. Risky actions return `needs_approval`, and MCP callers cannot approve them. Details: [docs/MCP.md](docs/MCP.md).

## Roadmap

| Milestone | What lands | Status |
|---|---|---|
| M1 | Read the screen: windows, monitors and the UI tree | Measured |
| M2 | Act: UI Automation first, then window messages and window control, then simulated input | Measured |
| M3 | Agent loop, rules fast path, local model, app index, habit memory | Measured |
| M4 | Tray app, hotkeys, status pill, kill switch, approvals, first-run setup | Building |
| M5 | MCP server, Claude skill file, phone steering page | Building |
| M6 | Voice: local speech-to-text, wake phrase, spoken replies | Planned |
| M7 | macOS | Building |

"Measured" means the milestone was built and run on a Windows PC. Source for these milestones is being published as each one is cleaned up.

## Building and running

Install and build instructions land with the first source release. Fathom is a Rust workspace; Windows is the primary target.

## Thanks

Fathom was shaped by reading open-source work in the same space, including DeskDive and OpenDive (both MIT). The full list of what influenced what, with licenses, lives in [docs/REFERENCES-mcp.md](docs/REFERENCES-mcp.md) and `docs/REFERENCES.md` as the code lands.

## License

MIT. See [LICENSE](LICENSE).
