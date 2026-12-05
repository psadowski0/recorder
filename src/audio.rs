//! Audio in and out.
//!
//! Recording runs the microphone callback on the audio thread and hands
//! blocks to a writer thread through a bounded channel: the callback never
//! blocks on a disk write, and the WAV is streamed to a `.part` file as it
//! arrives, so a crash cannot lose what was already recorded. Playback runs
//! the other way round: the WAV is read into memory, and the output callback
//! resamples and mixes it to the speaker's format.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};

/// How many callback blocks may queue before the writer falls behind.
const BLOCK_QUEUE: usize = 256;

pub struct RecordingSession {
    stream: Option<Stream>,
    sender: Option<crossbeam_channel::Sender<Vec<i16>>>,
    writer: Option<JoinHandle<Result<PathBuf>>>,
    frames: Arc<AtomicU64>,
    level: Arc<AtomicU32>,
    dropped: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    sample_rate: u32,
    final_path: PathBuf,
    finished: bool,
}

impl RecordingSession {
    /// Peak of the last block, 0.0..=1.0.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Seconds recorded, from the samples actually written: pausing freezes
    /// it without a separate clock.
    pub fn elapsed_secs(&self) -> f64 {
        self.frames.load(Ordering::Relaxed) as f64 / self.sample_rate as f64
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        if paused {
            self.level.store(0f32.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Stops the microphone, flushes the writer and returns the finished WAV.
    pub fn finish(mut self) -> Result<PathBuf> {
        self.finished = true;
        self.stop_and_join()
    }

    fn stop_and_join(&mut self) -> Result<PathBuf> {
        // Dropping the stream drops the callback, and with it its sender;
        // then the writer sees the channel close and finalizes the file.
        self.stream.take();
        self.sender.take();
        let Some(writer) = self.writer.take() else {
            return Ok(self.final_path.clone());
        };
        writer
            .join()
            .map_err(|_| anyhow!("the recording writer panicked"))?
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.stop_and_join();
        }
    }
}

/// Starts capturing from `device_name` (or the default microphone) into
/// `final_path`, written as a mono 16-bit WAV.
pub fn start_recording(device_name: Option<&str>, final_path: PathBuf) -> Result<RecordingSession> {
    let host = cpal::default_host();
    let device = find_input_device(&host, device_name).context("no microphone available")?;
    if let Ok(description) = device.description()
        && is_null_capture(description.name())
    {
        bail!("the default audio device is not a microphone");
    }
    let supported = device
        .default_input_config()
        .context("the microphone has no input configuration")?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let sample_rate = config.sample_rate;

    let frames = Arc::new(AtomicU64::new(0));
    let level = Arc::new(AtomicU32::new(0));
    let dropped = Arc::new(AtomicU64::new(0));
    let paused = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = crossbeam_channel::bounded::<Vec<i16>>(BLOCK_QUEUE);

    let part_path = part_path(&final_path);
    let writer_frames = frames.clone();
    let writer_part = part_path.clone();
    let writer_final = final_path.clone();
    let writer = thread::spawn(move || -> Result<PathBuf> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let file = File::create(&writer_part)
            .with_context(|| format!("could not create {}", writer_part.display()))?;
        let mut writer = hound::WavWriter::new(BufWriter::new(file), spec)?;
        let mut written = 0u64;
        while let Ok(block) = receiver.recv() {
            for sample in block {
                writer.write_sample(sample)?;
                written += 1;
            }
            writer_frames.store(written, Ordering::Relaxed);
        }
        writer.finalize()?;
        std::fs::rename(&writer_part, &writer_final)?;
        Ok(writer_final)
    });

    let cb_level = level.clone();
    let cb_paused = paused.clone();
    let cb_dropped = dropped.clone();
    let tx = sender.clone();
    let stream = match sample_format {
        SampleFormat::F32 => build_input::<f32>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::I16 => build_input::<i16>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::U16 => build_input::<u16>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::I32 => build_input::<i32>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::F64 => build_input::<f64>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::I8 => build_input::<i8>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        SampleFormat::U8 => build_input::<u8>(
            &device, &config, tx, cb_level, cb_paused, cb_dropped,
        ),
        other => Err(anyhow!("unsupported microphone sample format {other}")),
    };

    let stream = match stream.and_then(|stream| {
        stream.play().map_err(|e| anyhow!(e))?;
        Ok(stream)
    }) {
        Ok(stream) => stream,
        Err(error) => {
            drop(sender);
            let _ = writer.join();
            let _ = std::fs::remove_file(&part_path);
            return Err(error);
        }
    };

    Ok(RecordingSession {
        stream: Some(stream),
        sender: Some(sender),
        writer: Some(writer),
        frames,
        level,
        dropped,
        paused,
        sample_rate,
        final_path,
        finished: false,
    })
}

fn build_input<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    sender: crossbeam_channel::Sender<Vec<i16>>,
    level: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let stream = device.build_input_stream::<T, _, _>(
        *config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mut out = Vec::with_capacity(data.len() / channels.max(1));
            let peak = push_mono(data, channels, &mut out);
            level.store(peak.to_bits(), Ordering::Relaxed);
            if paused.load(Ordering::Relaxed) {
                level.store(0f32.to_bits(), Ordering::Relaxed);
                return;
            }
            if let Err(error) = sender.try_send(out) {
                let block = error.into_inner();
                dropped.fetch_add(block.len() as u64, Ordering::Relaxed);
            }
        },
        |error| eprintln!("microphone error: {error}"),
        None,
    )?;
    Ok(stream)
}

/// Mixes interleaved samples down to mono `i16`, returning the block's peak.
pub fn push_mono<T>(data: &[T], channels: usize, out: &mut Vec<i16>) -> f32
where
    T: Sample,
    f32: FromSample<T>,
{
    let channels = channels.max(1);
    let mut peak = 0f32;
    for frame in data.chunks(channels) {
        let mut sum = 0f32;
        for sample in frame {
            sum += f32::from_sample(*sample);
        }
        let mono = (sum / frame.len() as f32).clamp(-1.0, 1.0);
        peak = peak.max(mono.abs());
        out.push((mono * i16::MAX as f32) as i16);
    }
    peak
}

fn part_path(final_path: &Path) -> PathBuf {
    let mut part = final_path.as_os_str().to_os_string();
    part.push(".part");
    PathBuf::from(part)
}

pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            if let Ok(description) = device.description() {
                let name = description.name().to_string();
                // The ALSA null device "captures" as fast as it is read,
                // producing silence: never offer it as a microphone.
                if !is_null_capture(&name) && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

pub fn is_null_capture(name: &str) -> bool {
    name.starts_with("Discard all samples")
}

pub fn default_input_name() -> Option<String> {
    let host = cpal::default_host();
    let device = host.default_input_device()?;
    Some(device.description().ok()?.name().to_string())
}

fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    if let Some(name) = name
        && let Ok(devices) = host.input_devices()
    {
        for device in devices {
            if device
                .description()
                .is_ok_and(|description| description.name() == name)
            {
                return Some(device);
            }
        }
    }
    host.default_input_device()
}

// ---------------------------------------------------------------- playback

pub struct Player {
    playback: Option<Playback>,
}

struct Playback {
    _stream: Stream,
    finished: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
    total_output_frames: f64,
}

impl Player {
    pub fn new() -> Self {
        Self { playback: None }
    }

    pub fn play(&mut self, path: &Path) -> Result<()> {
        self.stop();
        let (samples, file_rate) = read_wav_mono(path)?;
        if samples.is_empty() {
            bail!("the recording is empty");
        }

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .context("no speaker available")?;
        let supported = device
            .default_output_config()
            .context("the speaker has no output configuration")?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let ratio = file_rate as f64 / config.sample_rate as f64;

        let samples = Arc::new(samples);
        let position = Arc::new(AtomicU64::new(0));
        let playing = Arc::new(AtomicBool::new(true));
        let finished = Arc::new(AtomicBool::new(false));

        let stream = match sample_format {
            SampleFormat::F32 => build_output::<f32>(
                &device,
                &config,
                samples.clone(),
                ratio,
                position.clone(),
                playing.clone(),
                finished.clone(),
            ),
            SampleFormat::I16 => build_output::<i16>(
                &device,
                &config,
                samples.clone(),
                ratio,
                position.clone(),
                playing.clone(),
                finished.clone(),
            ),
            SampleFormat::U16 => build_output::<u16>(
                &device,
                &config,
                samples.clone(),
                ratio,
                position.clone(),
                playing.clone(),
                finished.clone(),
            ),
            SampleFormat::I32 => build_output::<i32>(
                &device,
                &config,
                samples.clone(),
                ratio,
                position.clone(),
                playing.clone(),
                finished.clone(),
            ),
            SampleFormat::F64 => build_output::<f64>(
                &device,
                &config,
                samples.clone(),
                ratio,
                position.clone(),
                playing.clone(),
                finished.clone(),
            ),
            other => bail!("unsupported speaker sample format {other}"),
        }?;
        stream.play()?;

        self.playback = Some(Playback {
            _stream: stream,
            finished,
            position,
            total_output_frames: samples.len() as f64 / ratio,
        });
        Ok(())
    }

    pub fn stop(&mut self) {
        self.playback = None;
    }

    pub fn is_active(&self) -> bool {
        self.playback.is_some()
    }

    pub fn is_finished(&self) -> bool {
        self.playback
            .as_ref()
            .is_some_and(|p| p.finished.load(Ordering::Relaxed))
    }

    pub fn progress(&self) -> f64 {
        let Some(playback) = &self.playback else {
            return 0.0;
        };
        if playback.total_output_frames <= 0.0 {
            return 0.0;
        }
        (playback.position.load(Ordering::Relaxed) as f64 / playback.total_output_frames)
            .clamp(0.0, 1.0)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_output<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    samples: Arc<Vec<f32>>,
    ratio: f64,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let stream = device.build_output_stream::<T, _, _>(
        *config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            for frame in data.chunks_mut(channels.max(1)) {
                let value = next_output_frame(&samples, ratio, &position, &playing, &finished);
                let sample = T::from_sample(value * 0.95);
                for out in frame {
                    *out = sample;
                }
            }
        },
        |error| eprintln!("speaker error: {error}"),
        None,
    )?;
    Ok(stream)
}

/// One output frame: linearly resamples the recording for the speaker's
/// rate and advances the position. Split out of the callback so the math is
/// testable without a sound card.
fn next_output_frame(
    samples: &[f32],
    ratio: f64,
    position: &AtomicU64,
    playing: &AtomicBool,
    finished: &AtomicBool,
) -> f32 {
    if !playing.load(Ordering::Relaxed) {
        return 0.0;
    }
    let pos = position.load(Ordering::Relaxed);
    let index = pos as f64 * ratio;
    if index >= samples.len() as f64 {
        finished.store(true, Ordering::Relaxed);
        playing.store(false, Ordering::Relaxed);
        return 0.0;
    }
    let i = index.floor() as usize;
    let fraction = index - i as f64;
    let a = samples[i] as f64;
    let b = samples.get(i + 1).copied().unwrap_or(samples[i]) as f64;
    position.store(pos + 1, Ordering::Relaxed);
    (a + (b - a) * fraction) as f32
}

/// Reads a WAV into mono `f32` samples plus its sample rate.
pub fn read_wav_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("could not open {}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    let interleaved: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .map(|s| s.unwrap_or(0.0))
            .collect(),
        (hound::SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect(),
        (hound::SampleFormat::Int, 24) => reader
            .samples::<i32>()
            .map(|s| s.unwrap_or(0) as f32 / 8_388_608.0)
            .collect(),
        (hound::SampleFormat::Int, 32) => reader
            .samples::<i32>()
            .map(|s| s.unwrap_or(0) as f32 / 2_147_483_648.0)
            .collect(),
        (format, bits) => bail!("unsupported WAV format: {format:?}, {bits} bits"),
    };
    let mono = if channels <= 1 {
        interleaved
    } else {
        interleaved
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
            .collect()
    };
    Ok((mono, spec.sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_stereo_to_mono_and_reports_the_peak() {
        let data = [0.5f32, 0.5, -1.0, 0.0, 0.25, -0.25];
        let mut out = Vec::new();
        let peak = push_mono(&data, 2, &mut out);
        assert_eq!(out.len(), 3);
        assert!((peak - 0.5).abs() < 0.01);
        assert_eq!(out[0], i16::MAX / 2);
        assert!((out[1] as f32 / i16::MAX as f32 + 0.5).abs() < 0.01);
    }

    #[test]
    fn converts_other_sample_formats() {
        let data = [0i16, i16::MAX, i16::MIN, 0];
        let mut out = Vec::new();
        let peak = push_mono(&data, 1, &mut out);
        assert_eq!(out.len(), 4);
        assert!(peak > 0.99);
    }

    #[test]
    fn reads_back_a_written_wav_as_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..800 {
            writer.write_sample(10_000i16).unwrap();
            writer.write_sample(10_000i16).unwrap();
        }
        writer.finalize().unwrap();

        let (samples, rate) = read_wav_mono(&path).unwrap();
        assert_eq!(rate, 8000);
        assert_eq!(samples.len(), 800);
        assert!((samples[0] - 10_000.0 / 32768.0).abs() < 0.001);
    }

    #[test]
    fn playback_finishes_after_the_last_sample() {
        let samples = vec![0.0, 0.5, 1.0];
        let position = AtomicU64::new(0);
        let playing = AtomicBool::new(true);
        let finished = AtomicBool::new(false);
        let out: Vec<f32> = (0..4)
            .map(|_| next_output_frame(&samples, 1.0, &position, &playing, &finished))
            .collect();
        assert_eq!(out, vec![0.0, 0.5, 1.0, 0.0]);
        assert!(finished.load(Ordering::Relaxed));
        assert!(!playing.load(Ordering::Relaxed));
    }

    #[test]
    fn playback_resamples_between_rates() {
        let samples = vec![0.0, 1.0];
        let position = AtomicU64::new(0);
        let playing = AtomicBool::new(true);
        let finished = AtomicBool::new(false);
        // The speaker runs at twice the file rate.
        let first = next_output_frame(&samples, 0.5, &position, &playing, &finished);
        let second = next_output_frame(&samples, 0.5, &position, &playing, &finished);
        assert_eq!(first, 0.0);
        assert!((second - 0.5).abs() < 1e-6);
    }

    #[test]
    fn part_files_sit_next_to_the_final_file() {
        assert_eq!(
            part_path(Path::new("/tmp/a.wav")),
            PathBuf::from("/tmp/a.wav.part")
        );
    }

    #[test]
    #[ignore = "needs a microphone"]
    fn records_from_the_microphone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let session = start_recording(None, path.clone()).expect("a microphone");
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let elapsed = session.elapsed_secs();
        println!("audio seconds after 1.2s of wall time: {elapsed}");
        let finished = session.finish().expect("the finished WAV");
        assert_eq!(finished, path);
        assert!(elapsed > 0.5, "recorded {elapsed}s");
        assert!(elapsed < 3.0, "ran unpaced: {elapsed}s in 1.2s");
        let duration = crate::library::wav_duration(&path).expect("a readable WAV");
        assert!(duration > 0.5, "WAV holds {duration}s");
    }
}
