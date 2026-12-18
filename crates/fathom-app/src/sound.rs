//! Soft synthesized cues. Everything is generated here (sine tones with a smooth envelope),
//! so there are no audio files, nothing to license, and nothing to download. Played with
//! `PlaySoundW` straight from memory. Settings live in `config.json`:
//! `"sounds": {"master": true, "volume": 0.5, "off": ["listening"], "ambient": false}`.
//! (The optional ambient bed is not implemented; the setting is accepted and ignored.)

use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    Listening,
    Started,
    Done,
    Approval,
    Stopped,
    Error,
}

impl Cue {
    pub const ALL: [Cue; 6] = [
        Cue::Listening,
        Cue::Started,
        Cue::Done,
        Cue::Approval,
        Cue::Stopped,
        Cue::Error,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Cue::Listening => "listening",
            Cue::Started => "started",
            Cue::Done => "done",
            Cue::Approval => "approval",
            Cue::Stopped => "stopped",
            Cue::Error => "error",
        }
    }
    /// (frequency Hz, milliseconds, relative gain) per note.
    fn notes(self) -> &'static [(f32, u32, f32)] {
        match self {
            Cue::Listening => &[(587.3, 70, 0.8), (880.0, 110, 1.0)],
            Cue::Started => &[(659.3, 90, 0.8)],
            Cue::Done => &[(523.3, 80, 0.8), (659.3, 80, 0.9), (784.0, 150, 1.0)],
            Cue::Approval => &[(740.0, 110, 0.9), (740.0, 110, 0.9)],
            Cue::Stopped => &[(659.3, 80, 0.9), (440.0, 160, 0.9)],
            Cue::Error => &[(311.1, 140, 0.9), (261.6, 180, 0.9)],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub master: bool,
    pub volume: f32,
    pub off: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            master: true,
            volume: 0.35,
            off: vec![],
        }
    }
}

pub fn load_settings() -> Settings {
    let mut s = Settings::default();
    let path = fathom_core::home_dir().join("config.json");
    if let Ok(t) = std::fs::read_to_string(path)
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
        && let Some(o) = v.get("sounds")
    {
        if let Some(b) = o.get("master").and_then(|x| x.as_bool()) {
            s.master = b;
        }
        if let Some(f) = o.get("volume").and_then(|x| x.as_f64()) {
            s.volume = (f as f32).clamp(0.0, 1.0);
        }
        if let Some(a) = o.get("off").and_then(|x| x.as_array()) {
            s.off = a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_lowercase))
                .collect();
        }
    }
    s
}

/// 16-bit mono WAV bytes for a cue at a volume.
pub fn render(cue: Cue, volume: f32) -> Vec<u8> {
    let rate = 22_050u32;
    let mut pcm: Vec<i16> = Vec::new();
    for &(freq, ms, gain) in cue.notes() {
        let n = (rate as u64 * ms as u64 / 1000) as usize;
        for i in 0..n {
            let t = i as f32 / rate as f32;
            let pos = i as f32 / n as f32;
            // Smooth attack and a long exponential-ish tail: no clicks, soft edges.
            let env = (pos * 12.0).min(1.0) * (1.0 - pos).powf(1.6);
            let tone = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.8
                + (4.0 * std::f32::consts::PI * freq * t).sin() * 0.12;
            pcm.push((tone * env * gain * volume * 0.5 * i16::MAX as f32) as i16);
        }
        // A short gap between notes.
        pcm.extend(std::iter::repeat_n(0, (rate / 100) as usize));
    }
    let data_len = (pcm.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + pcm.len() * 2);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

static BANK: OnceLock<Vec<(Cue, Vec<u8>)>> = OnceLock::new();
static SETTINGS: OnceLock<Settings> = OnceLock::new();

/// Play a cue (asynchronously). Returns false when it was skipped by a setting.
#[cfg(windows)]
pub fn play(cue: Cue) -> Result<bool, String> {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    let s = SETTINGS.get_or_init(load_settings);
    if !s.master || s.off.iter().any(|n| n == cue.name()) {
        return Ok(false);
    }
    let bank = BANK.get_or_init(|| {
        Cue::ALL
            .iter()
            .map(|c| (*c, render(*c, s.volume)))
            .collect()
    });
    let wav = &bank.iter().find(|(c, _)| *c == cue).unwrap().1;
    // SAFETY: `wav` lives in a static for the whole process, as SND_MEMORY|SND_ASYNC needs;
    // it is a complete RIFF/WAVE image built above.
    let ok = unsafe {
        PlaySoundW(
            wav.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        Err("PlaySoundW returned false (no audio output device?)".into())
    } else {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_well_formed_and_quiet() {
        for c in Cue::ALL {
            let w = render(c, 0.35);
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
            let n = u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize;
            assert_eq!(w.len(), 44 + n);
            let peak = w[44..]
                .chunks(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!(peak > 100, "{c:?} is silent");
            assert!(peak < 8000, "{c:?} too loud: {peak}");
        }
    }
}
