# Fathom: faster local AI (research, 2026-12-16)

Every number below comes from a source I opened. Where I found no number, it says "not found". These are other people's single-machine blog benchmarks, so treat them as direction, not truth. The real answer comes from benchmarking your PC.

## 0. The finding that changes the plan
Ollama is not the main reason local AI feels slow.
- Ollama's decode overhead is about 10-14% versus raw llama.cpp (77.0 vs 69.1 tok/s on an RTX 5060 Ti; 53.5 vs 46.2 on an M3 Max). [inventivehq](https://inventivehq.com/blog/ollama-vs-llama-cpp-vs-lm-studio-benchmark)
- What users actually wait for is (a) loading the model, (b) reading the prompt (prefill), (c) "thinking" tokens. One Gemma 4 user got 33 tok/s but 8 s to first token on a ~2,000-token prompt: the time was "overwhelmingly spent reading the input". [towardsai](https://pub.towardsai.net/my-local-gemma-4-ran-at-33-tokens-second-why-did-i-wait-eight-seconds-to-first-token-3fa027906220)
- Fathom's job is short: read a 1-3k token screen outline, emit ~20-40 tokens of action. So the speed levers are: keep the model resident, cache the fixed prompt prefix, force structured output (grammar), disable thinking, use a small model. A runtime swap alone buys ~10%.

## 1. Runtime ranking (for Fathom, Windows, embedded)
| Rank | Runtime | Embed in Rust binary? | License | Speed evidence | Verdict |
|---|---|---|---|---|---|
| 1 | **llama.cpp via `llama-cpp-2` crate** (v0.1.161; features cuda, vulkan, metal, rocm, webgpu, dynamic-backends) | Yes, in-process FFI, no server | MIT | Fastest of the three GGUF runners: 77.0 tok/s (RTX 5060 Ti, Qwen2.5-Coder-7B Q4) | **Default pick.** Needs C++ build tools (already needed for whisper-rs). Grammar/JSON-schema sampling supported by llama.cpp |
| 2 | **mistral.rs** (v0.9.5, `mistralrs` crate) | Yes, pure Rust engine API | MIT | Own benchmarks beat llama.cpp on CUDA Q8/BF16; vendor claim, not independent | Strong alternative. Tool calling with grammar enforcement. Windows install script exists; Vulkan/DirectML not confirmed, so non-NVIDIA GPUs unclear |
| 3 | **Foundry Local / ONNX Runtime** (Rust crate `foundry-local-sdk`) | Yes, one native DLL in-process | not stated on docs page | No independent numbers found | Only option that targets NPUs (AMD, Qualcomm) and OpenVINO. Worth benchmarking only if your PC has an NPU. Models limited to ONNX catalog |
| 4 | LM Studio | No (closed GUI app, separate process) | proprietary app | 76.8 tok/s on RTX; 38.2 vs 53.5 on M3 Max (stale bundled llama.cpp) | Fine for testing, not for shipping |
| 5 | Ollama | No (separate server) | MIT | 69.1 tok/s, ~10% behind | Keep as optional backend; easiest for users |
| n/a | vLLM | Linux/WSL2 server, 21.6 GB VRAM pre-allocated in one test | Apache-2.0 | Wins only with many parallel streams | Wrong tool: Fathom is one user, one stream |
| n/a | candle, MLC-LLM, ExLlamaV2/V3, LiteRT-LM | **Not researched / not verified.** LiteRT-LM published Windows numbers (below) but I did not confirm a Rust binding | | | Say so rather than guess |

One discarded source: a Windows 11 benchmark of Ollama v0.3.12 / LM Studio 0.3.2 / vLLM 0.6.1 is far out of date and its headline claims contradict its own table. I did not use it.

## 2. Model ranking (for the UIA-outline + action-JSON job)
There is no trustworthy head-to-head for "Fathom-style" tool use. The data I could open:
- Docker's tool-selection test (21 models, M4 Max): Qwen3 8B Q4 F1 0.919, Qwen3 14B 0.971, Gemma3 4B 0.733, Llama 3.2 3B 0.727. Caveat: Qwen3 took ~84 s per interaction there (thinking mode on), so latency numbers are not usable. [docker.com](https://www.docker.com/blog/local-llm-tool-calling-a-practical-evaluation/)
- Artificial Analysis Intelligence Index, Qwen3.5 reasoning variants: 9B = 32, 4B = 27, 2B = 16, 0.8B = 9 (next-best under 10B scored 16). No tool-use score. [artificialanalysis](https://artificialanalysis.ai/articles/qwen3-5-small-models)
- Gemma 4 E2B (2.58 GB) on Intel Lunar Lake GPU: 3,751 tok/s prefill, 48 tok/s decode, 0.3 s TTFT. E4B (3.65 GB): 1,202 prefill, 25 decode, 0.9 s TTFT. On an RTX 4090: E2B 11,234 prefill / 143 decode, 0.1 s TTFT. [Google LiteRT-LM](https://developers.google.com/edge/litert-lm/models/gemma-4)
- FunctionGemma 270M: accuracy 58% -> 85% on Google's mobile-actions eval **after fine-tuning**. License and speed numbers not stated on the page. [Google blog](https://blog.google/technology/developers/functiongemma/)
- Fast MoE models (Qwen3 30B-A3B at 125.6 tok/s on an RTX 3090) "can't maintain context for multi-step chains" in one author's 25-test run. [dev.to](https://dev.to/olivier-coreprose/i-benchmarked-24-local-llm-models-for-openclaw-agent-tool-calling-on-rtx-3090-o67)

| Slot | Candidates to benchmark on your PC | Why | Open question |
|---|---|---|---|
| Tier 1 (instant, 1-3 actions) | **Qwen3.5 2B and 4B** (Apache-2.0, Mar 2026) | Best intelligence-index scores in size class | No tool-calling score found; must test |
| | **Gemma 4 E2B / E4B** (Apache-2.0, Apr 2026) | Published low TTFT on Windows GPU | Function-calling accuracy unverified (one article I could not open) |
| | **Fine-tuned FunctionGemma 270M** | Tiniest, near-instant; fine-tuning is its intended use | License not confirmed; narrow, fails on novel requests |
| | Ministral 3 3B, Granite 4.1 3B, SmolLM3 3B | Apache-class, tool-minded | Thin evidence |
| Tier 2 (long tasks) | Qwen3.5 9B, Qwen3 8B/14B, Nemotron 3 Nano 30B-A3B | Higher accuracy | Slower; thinking mode must be controlled |
| Coding / proactivity | **Not found.** No reliable comparative data on "proactivity". I won't invent a ranking | | Define it as a test (see section 5) |

## 3. The "Onyx / Ox" model
Most likely **Ox Alpha**. It appeared on OpenRouter in August 2026 with no named developer and impressed developers [(You.com)](https://for.you.com/posts/mystery-model-ox-alpha-stuns-devs-amid-nemotron-launch-af64b5ce). On 2026-08-26 Z.ai open-sourced it as **GLM-5.3-Flash**: a 320B-parameter mixture-of-experts model with 18B active, claimed 10x cheaper than its predecessor; weights on Hugging Face [(SiliconANGLE)](https://siliconangle.com/2026/08/26/z-ai-open-sources-ox-alpha-model-as-glm-5-3-flash/). Netcraft also reports impersonators of the name [(Netcraft)](https://www.netcraft.com/blog/nobody-claimed-ox-alpha-impersonators).
- Confirmed: name, maker (via SiliconANGLE's report that Z.ai released it as GLM-5.3-Flash), size.
- Not confirmed: license, tokens/s. I found no "Onyx" model matching your description.
- **It is not usable for Fathom locally**: 320B weights need hundreds of GB of memory even with 18B active. It is fast as a hosted API, not as a local default. If you meant a different, small model, tell me where you saw it.

## 4. Shrinking, customizing, shipping
| Technique | Speed gain | Cost / risk | Do it? |
|---|---|---|---|
| Pick a smaller model | Largest (decode and prefill scale with size) | Accuracy | Yes: tiering already does this |
| 4-bit quantization (Q4_K_M) | Smaller memory, faster decode on bandwidth-bound GPUs. Qwen3 8B Q4 scored 0.919 vs 0.933 F1 at F16 in Docker's test | Slight accuracy loss | Yes, default |
| Keep model resident + prefix (KV) cache for the fixed system prompt and tool schema | Removes load time and re-reading the fixed part every step | Some RAM/VRAM held permanently | **Yes, biggest win** |
| Grammar-constrained output (action schema) | Fewer wasted tokens, no retries on bad JSON | Small sampler cost | **Yes** |
| Thinking off for Tier 1 | Cuts hundreds of tokens | Lower accuracy on hard steps | Yes for Tier 1 |
| Multi-token prediction / speculative decoding | Google claims up to 2.2x decode on mobile GPU (Gemma 4 MTP) | Only for decode; our outputs are short | Later, low priority |
| Fine-tune on Fathom's action schema (LoRA) | Lets a 270M-1B model do the job: tiny and fast | Needs training data, and a pass of retraining per model; brittle outside the schema | Only after benchmarks show a stock model is too slow or inaccurate |
| Pruning / distillation | Possible but research-grade | High effort, quality risk | No |
| Cut the prompt (outline only the focused window, truncate) | Prefill is the real cost | Model sees less | **Yes**, free |

Bundle vs download:
| | Bundle in installer | Download at first run |
|---|---|---|
| Installer size | ~25 MB base + 1.5-4 GB model | ~25 MB |
| First use | Works offline, instantly | Wait for download; needs network |
| Updates | New installer to change model | Swap model any time |
| Verdict | Not recommended: a 2-4 GB installer, and model choice depends on your GPU | **Recommended**: setup wizard detects hardware, downloads a hash-verified model from Hugging Face with a progress bar, or points to a model the user already has |

Tiny model sizes for reference: Gemma 4 E2B is 2.58 GB, E4B 3.65 GB. Bigger than the "25 MB" base by 100x, which is why download-at-setup wins.

## 5. Recommended default stack (pending your benchmark)
1. **Tier 0**: rules + UIA, no model (unchanged).
2. **Runtime**: llama.cpp in-process via `llama-cpp-2` (CUDA or Vulkan build chosen at setup by detected GPU), keep-alive, prefix cache, grammar-constrained action JSON, thinking off. Ollama/OpenAI-compatible endpoints stay as optional backends.
3. **Tier 1 model**: whichever of Qwen3.5 2B/4B or Gemma 4 E2B/E4B wins the benchmark. FunctionGemma fine-tune is the stretch option.
4. **Tier 2**: Qwen3.5 9B or similar local, or Claude (opt-in).
5. **Delivery**: small installer; setup wizard downloads the model.

## 6. What must be measured on your PC (nothing hardware-specific is known yet)
For each candidate, with a real Fathom UIA outline (1k and 3k tokens) and a cold + warm run: time to first token, prefill tok/s, decode tok/s, total ms per step, RAM/VRAM, and pass/fail on ~30 fixed tasks (open app, type text, click named button, switch window, "proactive" cases such as noticing a dialog that needs dismissing). Compare: llama.cpp direct vs Ollama (same GGUF), CPU vs GPU, Q4 vs Q8, thinking on vs off. Report a table, no hiding of misses.

Not covered: candle, MLC-LLM, ExLlamaV2/V3, LiteRT-LM Rust bindings, and any independent tool-calling score for Qwen3.5 or Gemma 4. All benchmarks cited are single-machine blog posts.

---
# Addendum: measured on Shagnik's desktop (RTX 5070 Ti 16 GB, 7800X3D, 31 GB RAM, no NPU found)
llama.cpp b13385, Q4_K_M, flash attention on, thinking off. Full tables: `C:\Users\shagn\fathom-bench\RESULTS.md`.

| Model | Prompt tok/s (1k / 3k ctx) | Decode tok/s | Load ms (warm disk) | VRAM MiB | Cold step ms | Warm step ms |
|---|--:|--:|--:|--:|--:|--:|
| Qwen3.5 2B | 23,558 / 23,316 | 433 | 1,220 | 1,665 | 261 | 145-219 |
| Qwen3.5 4B | 10,341 / 10,235 | 210 | 1,759 | 3,361 | 467 | 239-392 |
| Gemma 4 E2B | 38,422 / 37,371 | 308 | 1,534 | 1,885 | 549 | 314-440 |
| Gemma 4 E4B | 8,674 (noisy) / 14,725 | 175 | 2,005 | 3,580 | 640 | 458-464 |

- A "step" = ~1.7k-token Notepad UI outline in, one JSON-schema-constrained action out.
- CPU only (Qwen3.5 2B): 514 prompt tok/s, 39.8 decode tok/s -> ~3.5 s per 1.7k-token step. Usable only with small outlines and caching.
- Vulkan on the same GPU: same prompt speed, decode 10-18% slower. Good cross-vendor fallback.
- Gemma reuses the prompt cache almost fully (re-reads 12-19 tokens); Qwen3.5 re-reads ~520 each step.
- Quality is only spot-checked (3 calls per model): all JSON valid; Qwen3.5 2B once chose the wrong action. Not a real accuracy benchmark.
- Not measured: Ollama (not installed), NPU, laptop 5080, contexts above 8k, screenshots.

## Gemma 4 abliterated variants
- Candidate: `llmfan46/gemma-4-E4B-it-ultra-uncensored-heretic-GGUF` (Heretic v1.2.0 method; card reports refusals 3/100 vs 99/100, KL divergence 0.0076, MMLU 68.60 vs 69.46; Q4_K_M 5.34 GB). Self-reported by the uploader, not independently verified.
- Another: `dancinlab/supergemma4-e4b-abliterated-GGUF`. Its card claims big gains (JSON exact 50 -> 100) with tool-call unchanged at 90.0. Treat as marketing until reproduced.
- Tradeoffs: abliteration edits weights to remove refusal behavior; small quality loss is typical (card shows ~1 point MMLU), but instruction-following and tool-call reliability must be measured on our own tasks. For a computer-control agent, safety must come from Fathom's permission gate, not model refusals, either way.
- License: Google's LiteRT-LM page lists Gemma 4 as Apache-2.0. The Gemma Terms of Use page (updated 2026-04-01) points to a separate "Gemma 4 license" whose URL ends in `apache_2`; I could not open that page directly. Older Gemma terms (and the supergemma card) require passing on the use restrictions and change notices for derivatives. Confirm on the official Gemma 4 license page before shipping a download link.

---
# Addendum 2: any-laptop scaling, warm-up, Qwen sizes, "Fathom 0"

## Qwen lineup (checked 2026-12-16)
- Qwen3.5 small series: 0.8B, 2B, 4B, 9B, Apache-2.0 (4B model page lists Apache-2.0; hybrid Gated DeltaNet + attention; thinking is ON by default, disable with `chat_template_kwargs {"enable_thinking": false}`; no /think /nothink switch).
- **Qwen4**: only one open model so far, Qwen4-35B-A3B (35B total, ~3B active, Apache-2.0, 1M context). It is verbose (about 205k output tokens per task in Artificial Analysis's runs) and far too big to be a startup-fast default. Smaller Qwen4 sizes are promised but unnamed. Not a fit now. Re-check later. [The New Stack](https://thenewstack.io/alibaba-qwen4-open-weights/)

## Size ladder by hardware (measured = on Shagnik's 5070 Ti desktop; others are estimates)
| Machine class | Model | Evidence |
|---|---|---|
| 8 GB+ dGPU | Qwen3.5 4B (3.4 GB VRAM, 240-390 ms warm step) | measured |
| 4-6 GB dGPU / good iGPU | Qwen3.5 2B (1.7 GB VRAM, 145-220 ms warm step) | measured on 5070 Ti; Vulkan decode only 10-18% slower |
| Integrated GPU (Intel/AMD) | Qwen3.5 2B or Gemma 4 E2B via Vulkan | Google's LiteRT-LM figure: Gemma 4 E2B on Intel Lunar Lake GPU 0.3 s TTFT, 3,751 prefill tok/s. Different runtime, not ours |
| CPU only | Qwen3.5 2B, small outlines, cached prefix | measured on 7800X3D (a fast CPU): 514 prompt tok/s, 39.8 decode tok/s, about 3.5 s per 1.7k-token step. Typical laptop CPUs will be slower; Lunar Lake CPU: 435 prefill, 30 decode (LiteRT-LM) |
| Very weak / 8 GB RAM | Qwen3.5 0.8B or Tier 0 only, or Claude | **0.8B not benchmarked yet** |
Laptop 5080: not reachable by the Remote Control session (only the desktop is registered), so not measured.

## Warm-up
Load at Fathom startup in the background (1.2-2.0 s measured with warm disk; first load after reboot is slower, unmeasured). Show "Getting ready..." in the tray, then "Ready". Unload after N idle minutes to free about 1.7-3.6 GB VRAM and reload on hotkey press, overlapping the load with the user speaking. Tier 0 works before the model is ready.

## "Fathom 0"
- Merging Qwen and Gemma into one model does not work: mergekit parameter merges need identical architectures and initializations; fusing different architectures requires extra training and is not a mergekit feature. [MergeKit paper](https://arxiv.org/html/2403.13257v3). Qwen3.5 (DeltaNet hybrid) and Gemma 4 differ in architecture. Passthrough/MoE merging makes a bigger model, the opposite of the goal.
- Realistic path: one base (Qwen3.5 2B and 4B), LoRA fine-tune on Fathom's action schema plus UIA-outline examples, quantize to GGUF, ship as "Fathom-0" with a download link. Same architecture = same llama.cpp speed, so the gain is accuracy, shorter outputs, and fewer retries, not raw speed.
- License: Apache-2.0 allows modification, renaming and redistribution; keep the license text and attribution notice and state changes. Gemma 4 terms could not be confirmed here (see Addendum 1), so Qwen is the safer base.
- Training data caution: generating examples with Claude outputs may be restricted by Anthropic's terms; I did not verify. Safer sources: Tier 0 parser traces, scripted UIA tasks, human-corrected runs.

---
# Addendum 3: Gemma 4 stock vs abliterated, accuracy round (measured, 5070 Ti, llama.cpp b13385 CUDA, Q4_K_M)
| | Stock E4B | Heretic E4B |
|---|--:|--:|
| Prompt tok/s (1k / 3k) | 8,674 (noisy) / 14,725 | 15,392 / 14,968 |
| Decode tok/s | 174.7 | 168.8 |
| Load ms / VRAM MiB | 2,005 / 3,580 | 2,097 / 3,587 |
| Cold / warm step ms | 640 / 458-464 | 659 / 350-376 |

10 fixed single-step tasks on one ~1.8k-token Notepad outline (type text, Ctrl+S, click Save, open Settings, close window, scroll down, done, focus Calculator, dismiss dialog with "Don't Save", Ctrl+A), temperature 0, thinking off. Prompts are in `C:\Users\shagn\fathom-bench\RESULTS.md`.

| Model | Strict per-action schema | Loose schema (action+reason only) |
|---|--:|--:|
| Gemma 4 E4B stock | 10/10 | 2/10 |
| Gemma 4 E4B heretic | 10/10 | 8/10 |
| Gemma 4 E2B stock | 8/10 | 1/10 |
| Qwen3.5 4B | 9/10 | not run |

Findings: (1) speed identical, abliteration costs nothing measurable; (2) **the grammar must force every required field per action type**, since loose schemas failed mostly on missing element_id/text/direction; (3) E2B invented a key ("selectAll") and used a menu click instead of Ctrl+S; Qwen 4B clicked Exit instead of window Close; (4) 10 tasks per model is a small sample; multi-step runs, screenshots and refusal behaviour not tested; (5) keep permission policy in code, not in the model.

---
# Addendum 4 (2026-12-17): Nanbeige, Bonsai, "TwIL 8B", optional coding model
Desktop was disconnected, so nothing here is benchmarked on Shagnik's PC. Everything is from web sources and marked as vendor-reported where it is.

## Nanbeige
| Model | Facts | Fit for Fathom |
|---|---|---|
| Nanbeige4.3-33B (Oct 2026) | 33.1B dense, Apache-2.0, claims to beat Qwen3.8-27B on 18 of 20 benchmarks (lab-reported); ~20.8 GB at Q4_K_M | Too big for a 16 GB GPU. Not a candidate |
| Nanbeige4.3-3B (Dec 2026) | Looped transformer, ~3B non-embedding / ~4B total, Apache-2.0, 512K context, GGUF `Nanbeige/Nanbeige4.3-3B-GGUF`: Q4_K_M 2.79 GB, Q6_K 3.72 GB. Needs llama.cpp newer than July 2026 (PR #25994); our b13385 is newer | Candidate for Tier 2-lite / small coding, **not** Tier 1 |
- Speed (third-party, RTX A4000, tg128): Nanbeige 3B Q4_K_M 75.1 tok/s vs Qwen3.5 4B Q4_K_M 96.5 tok/s. CPU (8 vCPU): 7.5 vs 11.2 tok/s. The loop runs layers twice, so per-token compute is higher. [computingforgeeks](https://computingforgeeks.com/run-nanbeige-4-3-3b-locally/)
- VRAM at 32K context: 8.2 GB at Q4_K_M (large KV cache). Much heavier than Qwen3.5 2B (1.7 GB measured).
- Thinking is on by default; one test used all 8,192 tokens with no answer. Needs `enable_thinking=false` and a `max_tokens` cap. Tool calling worked in the author's tests.
- Conflict to note: Artificial Analysis index "15, top open model under 20B" (explainx) contradicts the earlier Qwen3.5 reasoning scores (4B = 27, 9B = 32). Different versions or settings; I did not compare them.
- Verdict: not faster than Qwen3.5 4B, heavier on memory. Worth one accuracy run, no more.

## Bonsai (PrismML, 1-bit / 2-bit)
- Bonsai 1 (earlier): Bonsai-8B, 8.19B params on the Qwen3-8B architecture, 1-bit weights, **1.16 GB file**, Apache-2.0. Vendor: 368 tok/s on RTX 4090 vs 59 for FP16; average benchmark 70.5 vs 79.3 for Qwen3 8B; BFCL 65.7. Self-reported. [HF card](https://huggingface.co/prism-ml/Bonsai-8B-gguf)
- Bonsai 2 / 2.5 (newer): 2B, 4B, 9B, 27B. The `Q2_0` format runs on upstream llama.cpp from b11556; `PQ2_0` / `PTQ1_0` and the MTP draft speedup (1.5-1.8x decode on NVIDIA) need the PrismML llama.cpp fork. [Bonsai-demo](https://raw.githubusercontent.com/PrismML-Eng/Bonsai-demo/main/README.md)
- Why it does not fix our bottleneck: Fathom steps are prefill-bound (read 1.7k tokens, write ~30). Bonsai's gains are in decode speed and file size. It helps disk and RAM on weak PCs, not latency.
- Risks: fork-only formats complicate embedding via `llama-cpp-2`; measurable accuracy loss.
- Verdict: possible "small download" option for low-end machines. Test Bonsai 2 4B in `Q2_0` on upstream llama.cpp later.

## "twil 8B" = TwIL 8B (confirmed name)
webAI, 2026-11-04. 8.79B dense, post-trained from IBM Granite 4.2 8B, 131K context, English text only. Q4_K_M 4.98 GiB (HF repo `prithivMLmods/TwIL-8B-GGUF` lists 5.35 GB). Self-reported: LiveCodeBench 81.6 (vs 65.6 Qwen3.5 9B in webAI's table), MATH-500 98.2, GPQA Diamond 70.2 (lower than Qwen3.5 9B 81.7). [MarkTechPost](https://www.marktechpost.com/2026/11/04/webai-twil-8b-reasoning-model/)
- **License: webAI Non-Commercial License 1.0**, not Apache. Fathom must not bundle or redistribute it, and any commercial Fathom use is blocked.
- It thinks at length (~19.5k tokens on hard problems) and needs a large token budget, so it is a batch/hard-task model, not an interactive one. No tool-calling info found. No speed numbers.

## Optional coding model recommendation
| Option | Size (Q4) | License | Note |
|---|---|---|---|
| **Qwen3.5 9B** (recommended default) | roughly 5-6 GB (estimate, not verified) | Apache-2.0 | Same family as Tier 1, same chat template and tool parser; Intelligence Index 32 |
| TwIL 8B (what Shagnik named) | 4.98 GiB | Non-commercial | Offer as "bring your own" at setup for personal use; strongest self-reported coding score; slow because it reasons long |
| Qwen3 8B | ~5 GB | Apache-2.0 per earlier sources | Older; fine fallback |
| Devstral Small 2 (24B) | ~15 GB | Apache-2.0 | Best agentic coder that fits 16 GB, but leaves no room for a resident Tier 1 model |
Setup UX: ask once ("Install a coding model? ~5 GB, optional"), default No, verify hash, never load unless a coding request is routed to it.
