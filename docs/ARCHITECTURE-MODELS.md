# Fathom multi-model architecture and ranking (2026-12-18)

Phone-readable version with the labeled diagram: https://claude.ai/artifact/A943v929K4MGch7jLxJWpE (private to Shagnik).

## Pipeline
1. Input: voice, text or hotkey, plus foreground app from UI Automation.
2. Rules + app index (no model): "open X", "type Y in Z", switch, scroll, keys. Budget < 1 ms (unmeasured). Hit -> act.
3. Scorer (no model): keywords, foreground app, length -> picks a lane. Budget < 1 ms (unmeasured).
4. Lanes:
   - 4A Fast lane, always loaded: Qwen3.5 2B, 1.7 GB VRAM, warm step 145-220 ms (measured).
   - 4B Accuracy lane, loaded on escalation: Qwen3.5 4B or Gemma 4 E4B, 3.4-3.6 GB, 240-460 ms (measured).
   - 4C Cloud lane, opt-in: Claude behind an outline compressor (focused window only, actionable elements only, changes since last step, cached prefix).
   - 4D Coding lane, optional install: Qwen3.5 9B (~5.3 GB file, ~6.8 GB at 8K ctx, third-party figures), warmed when an IDE is focused. Not benchmarked.
5. Strict per-action grammar + permission gate (code, not model).
6. Act: UIA patterns -> window messages -> SendInput.
7. Verify: re-read UIA tree; on failure retry one lane up. Log route and ms.

Escalation triggers: model emits `escalate`, invalid JSON twice, low token-probability confidence (hypothesis, untested), verify fails.

No separate router model: a classifier call costs a full step (145-460 ms measured) and Fathom steps are prefill-bound, so a tiny draft/router model saves little. A Qwen3.5 0.8B helper stays optional, only if the scorer misroutes often.

## Findings (web only this round; PC offline)
- Qwen4 "Fable-5 distilled" coding models: rank-32 LoRA on Qwen4-35B-A3B, 400 traces, 50 steps, no benchmarks, no speed numbers; Q4 22 GB plus an 11.5-21.8 GB engram table. Same architecture as base, so no speed gain expected. Trace-dataset terms unverified: do not ship.
- GLM-5.2: ~744B total / ~40B active, MIT, smallest GGUF ~217 GB. GLM-5.3-Flash ("Ox Alpha"): 320B / 18B active, MIT, smallest GGUF ~119 GB. 1-3 tok/s on one 24 GB GPU with offload for 5.2. Not local models. GLM-4.7-Flash (30B-A3B) not verified by me.
- Qwen memory ladder (Q4_K_M file / VRAM at 8K, third-party): 4B 2.6/4.1 GB, 9B 5.3/6.8, 27B (Qwen3.8) 15.3/17.2, 30B-A3B 17.3/19.1. Measured here: 2B 1.2 GB file / 1.7 GB VRAM, 4B 2.6 / 3.4.

## Ranking (100 points = Speed 35 + Accuracy 25 + Footprint 20 + License 10 + Evidence 10)
M = measured on Shagnik's PC, E = estimate from web sources.
| # | Model | Speed | Acc | Fit | Lic | Evid | Total |
|--:|---|--:|--:|--:|--:|--:|--:|
| 1 | Qwen3.5 2B (M) | 35 | 17 | 19 | 10 | 9 | 90 |
| 2 | Qwen3.5 4B (M) | 30 | 18 | 17 | 10 | 9 | 84 |
| 3 | Gemma 4 E4B (M) | 26 | 20 | 16 | 8 | 9 | 79 |
| 4 | Qwen3.5 0.8B, router only (E) | 35 | 10 | 20 | 10 | 3 | 78 |
| 5 | Gemma 4 E2B (M) | 26 | 15 | 19 | 8 | 7 | 75 |
| 6 | Bonsai 8B 1-bit (E) | 24 | 12 | 20 | 7 | 3 | 66 |
| 7 | Qwen3.5 9B (E) | 18 | 21 | 11 | 10 | 4 | 64 |
| 8 | Nanbeige4.3 3B (E) | 20 | 14 | 12 | 10 | 4 | 60 |
| 9 | Qwen3 30B-A3B class (E) | 12 | 14 | 3 | 10 | 6 | 45 |
| 10 | Qwen4 35B-A3B (+Fable-5 distill) (E) | 8 | 20 | 0 | 10 | 3 | 41 |
| 11 | Nanbeige4.3 33B (E) | 4 | 22 | 0 | 10 | 3 | 39 |
| 12 | GLM-5.2, API only (E) | 0 | 24 | 0 | 10 | 3 | 37 |
| 13 | GLM-5.3-Flash, API only (E) | 0 | 23 | 0 | 10 | 3 | 36 |
| 14 | TwIL 8B, non-commercial (E) | 8 | 14 | 11 | 0 | 3 | 36 |

Open: router overhead, 0.8B, Nanbeige, Bonsai and 9B benchmarks need the PC. Gemma 4 license needs confirmation.
