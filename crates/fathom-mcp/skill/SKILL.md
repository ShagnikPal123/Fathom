---
name: use-fathom
description: Drive the user's Windows PC through the Fathom MCP server (observe, act, run a task, stop). Use when the user says "use Fathom" or asks you to operate an app on their computer.
---

# Using Fathom

Fathom operates the user's PC in the background, preferring UI Automation over moving the real mouse.

## Choose the mode
- **Whole task, little supervision:** call `fathom_task` with plain language, then poll `fathom_status` every few seconds until `state` is `idle`.
- **Step by step (you decide each move):** loop `fathom_observe` -> `fathom_act` -> `fathom_observe` to verify.

## Rules
1. Read the outline from `fathom_observe` first; it is cheaper and more exact than the screenshot. Use `screenshot:false` or a small `max_size` to save tokens.
2. Target elements by the `ref` ids of the latest observation and pass its `observation_id`. After `outcome: stale`, observe again; never reuse old ids.
3. One action per `fathom_act`. Check `method` in the result: `send_input` means Fathom had to use the real cursor.
4. `outcome: needs_approval` means the action is risky (send, delete, buy, install, credentials) and waits for the person at the PC. You cannot approve it. Tell the user what is pending and stop retrying.
5. If the user says stop, or anything looks wrong, call `fathom_stop` immediately. Call `fathom_resume` only when the user asks to continue.
6. Admin (elevated) windows, apps without an accessibility tree, and games may not be controllable. Say so instead of guessing at pixels.

## Action examples
`{"type":"invoke","target":12}` · `{"type":"set_value","target":4,"text":"hello"}` · `{"type":"key","chord":"ctrl+s"}` · `{"type":"type","text":"hi"}` · `{"type":"scroll","target":7,"dx":0,"dy":-300}`

## Showing the user things

- `fathom_act` accepts an `annotate` action: `{"annotate":{"shape":"circle","at":{"Element":"Save"},"label":"Click here","ms":4000}}` (shapes: `circle`, `arrow` with `to`, `label`). It only draws; no input is sent. It needs the tray app running, otherwise the result says nothing was drawn.
- Teach-me mode (`fathom --teach do "..."`) points at each element instead of clicking it.
- Links: `fathom://do?task=open%20notes` runs a task; run `fathom register-url` once to enable them.
