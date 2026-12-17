# M3 status

Done (committed locally, nothing pushed):
- Tier-0 phrases, habit memory, agent loop, app index + matcher, Local/OpenAI-compatible/Claude backends, trimmer, do / continue / memory / apps / bench.
- Live tests: app discovery, phrases, memory, local models, bench (see docs/FEATURES.md).

Not done / follow-ups:
- In-process llama-cpp-2 (needs cmake + libclang + CUDA toolkit); subprocess is used.
- Live Claude call (no API key here); deep effort live run; kill-mid-action continue test.
- Calculator and close-Calculator bench tasks fail for every model: investigate.
- Gemma 4 licence check before making it a default.

Resume: cargo build --release, set FATHOM_LLAMA_SERVER and FATHOM_MODEL_PATH, then `fathom bench --model local`.
