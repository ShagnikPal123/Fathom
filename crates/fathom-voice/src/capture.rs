//! Live microphone capture through cpal (WASAPI on Windows). Converts whatever the
//! device delivers (any rate, channel count, sample type) into 16 kHz mono f32 and
//! forwards it to the voice engine.
//!
//! The returned [`MicCapture`] owns the OS stream; keep it alive, and keep it on the
//! thread that created it (some platforms' streams are not `Send`). Dropping it
//! stops capture.

use crate::audio::{Resampler, downmix};
use crate::engine::Input;
use crate::stt::VoiceError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::mpsc::Sender;

fn err(e: impl std::fmt::Display) -> VoiceError {
    VoiceError::Audio(e.to_string())
}

/// Names of the input devices, for the setup screen's microphone picker.
pub fn list_input_devices() -> Result<Vec<String>, VoiceError> {
    let host = cpal::default_host();
    let devices = host.input_devices().map_err(err)?;
    Ok(devices
        .filter_map(|d| d.description().ok().map(|d| d.name().to_string()))
        .collect())
}

pub struct MicCapture {
    _stream: cpal::Stream,
    pub device_name: String,
    pub native_rate: u32,
    pub native_channels: u16,
}

impl MicCapture {
    /// Start capturing from `device` (a name from [`list_input_devices`]) or the system default.
    pub fn start(device: Option<&str>, tx: Sender<Input>) -> Result<Self, VoiceError> {
        let host = cpal::default_host();
        let dev = match device {
            Some(want) => host
                .input_devices()
                .map_err(err)?
                .find(|d| d.description().is_ok_and(|x| x.name() == want))
                .ok_or_else(|| VoiceError::Audio(format!("microphone '{want}' not found")))?,
            None => host
                .default_input_device()
                .ok_or_else(|| VoiceError::Audio("no default microphone".into()))?,
        };
        let device_name = dev
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "?".into());
        let supported = dev.default_input_config().map_err(err)?;
        let fmt = supported.sample_format();
        let cfg = supported.config();
        let (rate, ch) = (cfg.sample_rate, cfg.channels);

        let on_err = |e: cpal::Error| eprintln!("fathom-voice: audio stream error: {e}");
        let stream = match fmt {
            SampleFormat::F32 => build::<f32>(&dev, cfg, rate, ch, tx, on_err)?,
            SampleFormat::I16 => build::<i16>(&dev, cfg, rate, ch, tx, on_err)?,
            SampleFormat::I32 => build::<i32>(&dev, cfg, rate, ch, tx, on_err)?,
            SampleFormat::U16 => build::<u16>(&dev, cfg, rate, ch, tx, on_err)?,
            other => {
                return Err(VoiceError::Audio(format!(
                    "unsupported microphone sample format {other:?}"
                )));
            }
        };
        stream.play().map_err(err)?;
        Ok(Self {
            _stream: stream,
            device_name,
            native_rate: rate,
            native_channels: ch,
        })
    }
}

fn build<T>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    rate: u32,
    channels: u16,
    tx: Sender<Input>,
    on_err: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, VoiceError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut resampler = Resampler::new(rate);
    let ch = channels as usize;
    dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            let f: Vec<f32> = data.iter().map(|s| s.to_sample::<f32>()).collect();
            let mono = downmix(&f, ch);
            let out = resampler.process(&mono);
            if !out.is_empty() {
                let _ = tx.send(Input::Audio(out));
            }
        },
        on_err,
        None,
    )
    .map_err(err)
}
