//! WAV helpers (feature `wav`).

use crate::{clean, Error, Options};
use std::path::Path;

fn io(e: impl std::fmt::Display) -> Error {
    Error::Io(e.to_string())
}

/// Read a WAV file (8/16/24/32-bit PCM or 32-bit float) into per-channel f32 buffers.
pub fn read_wav<P: AsRef<Path>>(path: P) -> Result<(Vec<Vec<f32>>, u32), Error> {
    let mut r = hound::WavReader::open(path.as_ref()).map_err(io)?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let inter: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>().map_err(io)?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>().map_err(io)?
        }
    };
    let frames = inter.len() / ch;
    let mut chans = vec![Vec::with_capacity(frames); ch];
    for i in 0..frames {
        for c in 0..ch {
            chans[c].push(inter[i * ch + c]);
        }
    }
    Ok((chans, spec.sample_rate))
}

/// Write per-channel f32 buffers as a 16-bit PCM WAV (TPDF dither).
pub fn write_wav<P: AsRef<Path>>(path: P, channels: &[Vec<f32>], sample_rate: u32) -> Result<(), Error> {
    let ch = channels.len().max(1);
    let spec = hound::WavSpec { channels: ch as u16, sample_rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path.as_ref(), spec).map_err(io)?;
    let frames = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    let mut seed: u32 = 0x1234_5678;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    for i in 0..frames {
        for c in channels {
            let d = rnd() - rnd();
            let v = (c[i] * 32767.0 + d).round().clamp(-32768.0, 32767.0) as i16;
            w.write_sample(v).map_err(io)?;
        }
    }
    w.finalize().map_err(io)
}

/// Clean a WAV file and write a 16-bit WAV. Each channel is cleaned independently.
pub fn clean_file<P: AsRef<Path>, Q: AsRef<Path>>(input: P, output: Q, opts: &Options) -> Result<(), Error> {
    let (chans, sr) = read_wav(input)?;
    crate::check_rate(sr)?;
    let out: Vec<Vec<f32>> = chans.iter().map(|c| clean(c, sr, opts)).collect();
    write_wav(output, &out, sr)
}
