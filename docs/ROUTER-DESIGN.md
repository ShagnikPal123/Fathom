# Fathom router ("switcher"): design

Goal: pick the right handler for each request **without adding latency**. Every stage must be cheaper than the work it saves.

## Key decision: no separate "identifier" LLM in the hot path
A classifier model call costs a full model step (measured on Shagnik's 5070 Ti: Qwen3.5 2B 145-220 ms warm, Gemma 4 E4B ~350-460 ms). That would add 150+ ms to every request and about double the cost of small ones. Instead the identifier is built from free signals plus the Tier 1 model's own output:

```
request ──► S1 rules + app index ──hit──► act            (target < 1 ms, no model)
              │ miss
              ▼
            S2 feature scorer (keywords, foreground app, file ext, length)   (target < 1 ms)
              │ picks handler + a confidence
              ├─ simple UI task ─► Tier 1 small model (resident), strict grammar,
              │                    has an `escalate` action ──► Tier 2 if it escalates or fails validation twice
              ├─ coding request ─► coding model (if installed) else Tier 2 / Claude
              └─ long / unclear ─► Tier 2 (bigger local or Claude, opt-in)
```

## Rules
1. **Cheapest first.** S1 handles "open X", "type Y in Z", "switch to W", "scroll", "press key" with no model.
2. **Free context signals.** Foreground window is an IDE or terminal, or the request mentions code, a file extension, "function", "refactor", "bug", "compile" -> coding hint. UIA gives the foreground app at no cost.
3. **Escalate inside the same call.** The Tier 1 grammar includes `escalate{reason}`. A wrong first guess costs one Tier 1 step (~150-400 ms measured), not a second router hop. Two schema failures or a repeated action also escalate.
4. **Keep models resident, warm the next one early.** Tier 1 loads at startup (1.2-2.0 s measured). The coding model loads only when (a) a coding request is routed, or (b) an IDE gets focus (speculative pre-warm while the user is still typing/speaking). Unload after idle minutes. VRAM budget check first: Tier 1 2B 1.7 GB + coding 8-9B ~5-6 GB fits a 16 GB GPU; on small GPUs swap instead of co-load and say so in the tray.
5. **Prompt caching per model.** Fixed prefix (system prompt + schema) cached; Gemma re-read only 12-19 tokens per warm step, Qwen3.5 ~520 (to improve).
6. **Strict per-action grammar** always (loose schema scored 2/10 vs 10/10 for E4B).
7. **Log the route** (handler, reason, ms) in the local action log so misroutes are visible.
8. **Permission gate stays in code**, independent of which handler ran.

## Overhead budget and how to verify
| Stage | Budget | Status |
|---|---|---|
| S1 rules | < 1 ms | not measured on PC |
| S2 scorer | < 1 ms | not measured on PC |
| Escalation cost | one Tier 1 step | measured per step (above) |
| Model swap (coding model) | ~2 s load, hidden by pre-warm | load 1.2-2.0 s measured for 2-4B; 8-9B unmeasured |
Test plan when the PC reconnects: add a timing counter around S1+S2 in the M3 code and run the 15-task set; require router overhead < 1% of total step time and no task slower than direct dispatch to its final handler.
