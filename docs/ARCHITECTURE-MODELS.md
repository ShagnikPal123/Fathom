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

## Halving voice-to-action latency (design targets; all "after" numbers are estimates)
Counted from end of speech. M = measured on Shagnik's PC, E = estimate, S = from a source.

| Stage (ms) | "Open Notepad" before | after | Long command (~10 steps) before | after |
|---|--:|--:|--:|--:|
| End-of-speech detection | 400 | 150 | 450 | 150 |
| Speech-to-text tail | 200 | 60 | 900 | 150 |
| Model calls | 0 | 0 | 10 x 300 = 3,000 | 5 x 250 = 1,250 |
| Act + wait + verify | 300 | 250 | 10 x 300 = 3,000 | 10 x 200 = 2,000 |
| **Total (all E)** | **900** | **460** | **7,350** | **3,550** |

Levers, in suggested order:
1. Shrink the prompt (focused window, actionable elements, deltas; ~600 tokens). Prefill is ~70 ms of a 145-220 ms 2B step (1.7k tokens at ~23k tok/s, M). Saves ~45 ms/step (E).
2. Shrink the answer (drop `reason`, compact action codes). Decode is ~70 ms of a 2B step (M); Gemma's long `reason` text cost 100-300 ms (M). Saves 40-250 ms/step (E).
3. Fix Qwen3.5 prompt caching (re-reads ~520 tokens per warm step, M; Gemma re-reads 12-19, M). A third-party test found prompt cache sped agent steps up 3.36x and a draft model added only 1.10x on top (S, one laptop), so cache first and skip speculative decoding for now.
4. Push-to-talk (end of speech = key release, 0 ms) or fire rules on a grammar-complete partial transcript after ~150 ms instead of 400+ ms silence; longer wait if the sentence could continue. OpenAI's realtime "semantic VAD" uses the same idea (S).
5. Streaming STT. Moonshine v2 response latency on an Apple M3 CPU: Tiny 50 ms, Small 148 ms, Medium 258 ms vs Whisper Small 1,940 ms; word error 12.0 / 7.8 / 6.7% (S, arXiv 2602.12241). License is only described as "permissive": verify. Not benchmarked on Windows or on this PC.
6. Wait on UI Automation events instead of fixed sleeps; re-read only the changed element (E, ~100 ms/step).
7. Batch up to 3 actions per model call with code-checked "wait for window X" conditions (E).
8. Pipeline: run safe first actions while the model plans the rest; risky actions still pass the permission gate (E).

Floor: the app's own launch and animations (a few hundred ms) cannot be removed, so the simple case bottoms out near 0.4-0.5 s.

## Act while the user speaks (design; nothing built or measured)
Streaming STT emits partial transcripts every 100-200 ms. An incremental rule parser reads the **stable prefix** (words unchanged for two updates and behind the recognizer lookahead; Moonshine v2 lookahead ~80 ms, S) and emits one-step stages. A plan ledger stores every early action with its undo; at end of speech the final parse is reconciled: matching stages commit, differing ones roll back, missing ones run.
Also: prefill the fixed prompt (system + schema + outline) into the KV cache while the user talks, so only ~20 transcript tokens remain at the end (E, saves ~70 ms/step); redo if the screen changes.

| Class | Examples | Early? | Undo |
|---|---|---|---|
| S0 invisible | resolve app name, warm model lane, read target outline, load coding model | yes, even on unstable words | none needed |
| S1 visible, reversible | launch/focus app, switch tab, scroll | yes, after the name is stable (2 agreeing partials) | close the app Fathom launched (only if nothing typed), refocus previous window |
| S2 dictation | type words into a field | yes, stable words only; hold back the last 1-2 | delete the changed tail and retype; fallback Ctrl+Z |
| S3 irreversible / external | send, delete, buy, install, submit, credentials, overwrite, close without saving, Enter in a chat box | never; waits for final transcript and permission prompt | n/a |

Rules: early action only for S0-S2, stable words, recorded undo, verifiable target (an app Fathom opened or a field the user named; early typing only into an empty field). Trigger words (send, delete, pay, buy, install) make the parser hold everything after them. Cancel phrases ("no", "wait", "scratch that", "cancel") roll back all uncommitted stages. Overlay marks early actions "tentative". Kill hotkey stops and undoes tentative stages. If more than 1 in 100 early actions are rolled back in testing, raise the stability bar or turn the feature off.

Latency from end of speech (all E):
| Command | Original | After levers 1-8 | + act while speaking |
|---|--:|--:|--:|
| "Open Notepad" | 900 ms | 460 ms | ~150-250 ms |
| "Write hello world" (Notepad open) | ~1,000 ms | ~600 ms | ~100 ms |
| "Open Notepad and type hello world" | ~1,500-2,500 ms | ~800 ms | ~350 ms |
| Long command (~10 steps) | 7,350 ms | 3,550 ms | ~2,500 ms |

Test plan: record the user's own voice commands; measure partial-transcript instability, rollback rate, and end-of-speech-to-done time.
