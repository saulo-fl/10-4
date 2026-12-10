//! Microphone capture (default input device) -> 16 kHz mono f32. Audio lives only in memory.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const TARGET_SR: u32 = 16_000;

pub struct Recording {
    pub stop: Arc<AtomicBool>,
    /// Current input level 0..1 (f32 bits), for the overlay bars.
    pub level: Arc<AtomicU32>,
    handle: JoinHandle<Result<Vec<f32>, String>>,
}

pub fn level_of(level: &AtomicU32) -> f32 {
    f32::from_bits(level.load(Ordering::Relaxed))
}

impl Recording {
    pub fn start(max_sec: f32) -> Recording {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0f32.to_bits()));
        let (s2, l2) = (stop.clone(), level.clone());
        let handle = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || capture(s2, l2, max_sec))
            .expect("spawn audio thread");
        Recording { stop, level, handle }
    }

    /// Stop (if not already) and return 16 kHz mono samples.
    pub fn finish(self) -> Result<Vec<f32>, String> {
        self.stop.store(true, Ordering::SeqCst);
        match self.handle.join() {
            Ok(r) => r,
            Err(_) => Err("audio thread panicked".into()),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }
}

fn capture(stop: Arc<AtomicBool>, level: Arc<AtomicU32>, max_sec: f32) -> Result<Vec<f32>, String> {
    let t_open = Instant::now();
    let host = cpal::default_host();
    let dev = host.default_input_device().ok_or("no input device")?;
    let cfg = dev
        .default_input_config()
        .map_err(|e| format!("input config: {e}"))?;
    let sr = cfg.sample_rate().0;
    let ch = cfg.channels() as usize;
    let fmt = cfg.sample_format();
    let buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(sr as usize * 30)));
    let (b2, l2) = (buf.clone(), level.clone());

    let push = move |mono: &mut dyn Iterator<Item = f32>| {
        let mut b = b2.lock().unwrap_or_else(|e| e.into_inner());
        let start = b.len();
        b.extend(mono);
        let n = (b.len() - start).max(1);
        let rms = (b[start..].iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
        // same scale as the old client: int16 RMS 6000 -> full bar
        let lvl = (rms * 32768.0 / 6000.0).min(1.0);
        l2.store(lvl.to_bits(), Ordering::Relaxed);
    };
    let err_fn = |e| crate::log!("audio stream error: {e}");
    let config: cpal::StreamConfig = cfg.clone().into();
    let stream = match fmt {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            &config,
            move |d: &[f32], _| push(&mut d.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32)),
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => dev.build_input_stream(
            &config,
            move |d: &[i16], _| {
                push(
                    &mut d
                        .chunks(ch)
                        .map(|f| f.iter().map(|&s| s as f32 / 32768.0).sum::<f32>() / ch as f32),
                )
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => dev.build_input_stream(
            &config,
            move |d: &[i32], _| {
                push(
                    &mut d
                        .chunks(ch)
                        .map(|f| f.iter().map(|&s| s as f32 / 2147483648.0).sum::<f32>() / ch as f32),
                )
            },
            err_fn,
            None,
        ),
        other => return Err(format!("unsupported sample format {other:?}")),
    }
    .map_err(|e| format!("build stream: {e}"))?;
    stream.play().map_err(|e| format!("play: {e}"))?;
    crate::log!(
        "mic open '{}' {} Hz x{} {:?} in {} ms",
        dev.name().unwrap_or_default(),
        sr,
        ch,
        fmt,
        t_open.elapsed().as_millis()
    );
    let t0 = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        if t0.elapsed().as_secs_f32() > max_sec {
            crate::log!("max {max_sec}s -> auto-stop");
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    level.store(0f32.to_bits(), Ordering::Relaxed);
    let raw = std::mem::take(&mut *buf.lock().unwrap_or_else(|e| e.into_inner()));
    resample(&raw, sr)
}

fn resample(x: &[f32], sr: u32) -> Result<Vec<f32>, String> {
    if sr == TARGET_SR || x.is_empty() {
        return Ok(x.to_vec());
    }
    use rubato::{FftFixedIn, Resampler};
    let chunk = 1024;
    let mut r =
        FftFixedIn::<f32>::new(sr as usize, TARGET_SR as usize, chunk, 2, 1).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(x.len() * TARGET_SR as usize / sr as usize + chunk);
    let mut pos = 0;
    while pos < x.len() {
        let need = r.input_frames_next();
        let mut block = vec![0f32; need];
        let n = need.min(x.len() - pos);
        block[..n].copy_from_slice(&x[pos..pos + n]);
        pos += n;
        let o = r.process(&[block], None).map_err(|e| e.to_string())?;
        out.extend_from_slice(&o[0]);
    }
    // drop the resampler delay and the zero padding tail
    let delay = r.output_delay();
    let want = (x.len() as u64 * TARGET_SR as u64 / sr as u64) as usize;
    let end = (delay + want).min(out.len());
    Ok(out[delay.min(end)..end].to_vec())
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// 16-bit PCM WAV in memory (for the local whisper-server request).
pub fn wav_bytes(x: &[f32]) -> Vec<u8> {
    let data_len = (x.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&TARGET_SR.to_le_bytes());
    v.extend_from_slice(&(TARGET_SR * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in x {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}
