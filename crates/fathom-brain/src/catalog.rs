//! What Fathom knows about the community builds of the models it can use, and the server
//! flags each one needs. Nothing here downloads anything: model files are chosen by the
//! user (setup or `config.json`), and Fathom only adapts how it launches them.
//!
//! Sources (read 2026-12-19): Unsloth's Qwen4-35B-A3B and Dynamic quant docs, the Qwen3.5
//! model card and Unsloth's Qwen3.5 GGUF benchmark page. See docs/MODELS.md.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Always-on, small, instant.
    Fast,
    /// Stronger, loaded only when a task needs a model; runs beside the fast one.
    Backup,
    /// Optional coding model (installed only if the user opts in at setup).
    Coding,
}

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub id: &'static str,
    pub role: Role,
    pub label: &'static str,
    /// Hugging Face repo of the build to take (community/Unsloth GGUFs, never re-uploaded).
    pub repo: &'static str,
    /// Which quant to pick, and why.
    pub quant: &'static str,
    pub file_gb: f32,
    pub vram_gb: f32,
    pub license: &'static str,
    pub note: &'static str,
}

const ENTRIES: &[Entry] = &[
    Entry {
        id: "qwen3.5-2b",
        role: Role::Fast,
        label: "Qwen3.5 2B",
        repo: "unsloth/Qwen3.5-2B-GGUF",
        quant: "UD-Q4_K_XL, else Q4_K_M. Not below 4-bit: Unsloth warns hybrid (DeltaNet) models lose most in attention/ssm tensors",
        file_gb: 1.3,
        vram_gb: 1.7,
        license: "Apache-2.0",
        note: "Measured 145-220 ms warm step on an RTX 5070 Ti",
    },
    Entry {
        id: "qwen3.5-4b",
        role: Role::Fast,
        label: "Qwen3.5 4B",
        repo: "unsloth/Qwen3.5-4B-GGUF",
        quant: "UD-Q4_K_XL, else Q4_K_M",
        file_gb: 2.7,
        vram_gb: 3.4,
        license: "Apache-2.0",
        note: "Measured 240-390 ms warm step; picked the right action more often than the 2B",
    },
    Entry {
        id: "qwen3.5-9b",
        role: Role::Backup,
        label: "Qwen3.5 9B",
        repo: "unsloth/Qwen3.5-9B-GGUF",
        quant: "UD-Q4_K_XL, else Q4_K_M",
        file_gb: 5.3,
        vram_gb: 6.8,
        license: "Apache-2.0",
        note: "Also the optional coding model; sizes from a third-party table, not measured here",
    },
    Entry {
        id: "qwen4-35b-a3b",
        role: Role::Backup,
        label: "Qwen4 35B-A3B",
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        quant: "UD-Q3_K_XL (Unsloth's pick for 16 GB cards) or UD-IQ4_XS; the n-gram (engram) table stays in RAM / on SSD",
        file_gb: 30.9,
        vram_gb: 12.0,
        license: "Apache-2.0",
        note: "35B total, ~3B active. Experts live in RAM (--n-cpu-moe), so it needs 32 GB RAM and loads slowly. Backup only",
    },
    Entry {
        id: "gemma-4-e4b",
        role: Role::Backup,
        label: "Gemma 4 E4B",
        repo: "unsloth/gemma-4-E4B-it-GGUF",
        quant: "Q4_K_M",
        file_gb: 4.7,
        vram_gb: 3.6,
        license: "Apache-2.0 per Google (confirm before shipping)",
        note: "Measured 10/10 on the single-step task set with the strict schema",
    },
];

pub fn entries() -> &'static [Entry] {
    ENTRIES
}

pub fn find(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}

/// True for a Qwen4 mixture-of-experts GGUF by file name.
pub fn is_qwen4(model: &Path) -> bool {
    model
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().contains("qwen4"))
}

/// The n-gram ("engram") table next to a Qwen4 model file, if one was downloaded beside it.
pub fn engram_table(model: &Path) -> Option<std::path::PathBuf> {
    let dir = model.parent()?;
    let own = model.file_name()?.to_owned();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let name = p.file_name()?.to_str()?.to_ascii_lowercase();
        if p.file_name() != Some(&own)
            && name.contains("engram")
            && (name.ends_with(".gguf") || name.ends_with(".gguf_file"))
        {
            return Some(p);
        }
    }
    None
}

/// Extra `llama-server` flags a model file needs to run lean on a 16 GB card. Flags the
/// installed server does not understand are dropped later (see `local::supported_args`), so
/// an older build still starts, just heavier.
pub fn extra_args_for(model: &Path) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    if is_qwen4(model) {
        let mut a = s(&[
            // Read weights on demand instead of copying them all into RAM.
            "--load-mode",
            "mmap",
            "--lazy-mode",
            "on",
            // The n-gram table is big and sparse: keep it out of VRAM.
            "-ot",
            "per_layer_token_embd=CPU",
            // Keep the expert weights of the first layers on the CPU; the rest on the GPU.
            "--n-cpu-moe",
            "20",
            // Cache hot experts in VRAM (Unsloth: ~70 -> ~127 tok/s on 16 GB).
            "--moe-cache-mib",
            "2048",
        ]);
        if let Some(t) = engram_table(model) {
            a.push("--ple".into());
            a.push(t.to_string_lossy().into_owned());
        }
        return a;
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_has_an_entry() {
        for r in [Role::Fast, Role::Backup] {
            assert!(entries().iter().any(|e| e.role == r));
        }
        assert!(find("QWEN4-35B-A3B").is_some());
        assert!(find("nope").is_none());
    }

    #[test]
    fn qwen4_gets_moe_flags_and_others_do_not() {
        let q = Path::new("C:/m/Qwen4-35B-A3B-UD-Q3_K_XL.gguf");
        let a = extra_args_for(q);
        assert!(a.windows(2).any(|w| w == ["--n-cpu-moe", "20"]));
        assert!(a.contains(&"-ot".to_string()));
        assert!(extra_args_for(Path::new("Qwen3.5-4B-Q4_K_M.gguf")).is_empty());
    }

    #[test]
    fn engram_table_is_passed_with_ple() {
        let dir = std::env::temp_dir().join(format!("fathom-engram-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("Qwen4-35B-A3B-UD-IQ4_XS.gguf");
        std::fs::write(&model, b"x").unwrap();
        std::fs::write(dir.join("Qwen4-35B-A3B-engram-IQ4_NL.gguf_file"), b"y").unwrap();
        let a = extra_args_for(&model);
        let i = a.iter().position(|x| x == "--ple").expect("--ple");
        assert!(a[i + 1].contains("engram"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
