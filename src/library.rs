//! The recordings on disk: where they live, how they are named, and how a
//! duration or a timestamp is shown.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Local};

#[derive(Clone, Debug)]
pub struct Recording {
    pub path: PathBuf,
    pub name: String,
    pub duration: Option<f64>,
    pub modified: SystemTime,
    pub size: u64,
}

/// Omarchy keeps media in the XDG folders; recordings go under Music.
pub fn recordings_dir() -> PathBuf {
    let base = dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Music")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("Recordings")
}

pub fn ensure_recordings_dir() -> std::io::Result<PathBuf> {
    let dir = recordings_dir();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The `.wav` files in the folder, newest first. In-progress `.part` files
/// and anything that is not a WAV are ignored.
pub fn scan(dir: &Path) -> Vec<Recording> {
    let mut recordings = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return recordings;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        recordings.push(Recording {
            duration: wav_duration(&path),
            name,
            modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            size: metadata.len(),
            path,
        });
    }
    recordings.sort_by_key(|recording| std::cmp::Reverse(recording.modified));
    recordings
}

/// Length of a WAV in seconds, read from its header without decoding audio.
pub fn wav_duration(path: &Path) -> Option<f64> {
    let reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    if spec.sample_rate == 0 {
        return None;
    }
    Some(reader.duration() as f64 / spec.sample_rate as f64)
}

/// `Recording 2026-12-05 14-03-22`, the stem of a new file.
pub fn new_recording_stem(now: DateTime<Local>) -> String {
    format!("Recording {}", now.format("%Y-%m-%d %H-%M-%S"))
}

/// A path that does not exist yet, adding ` (2)`, ` (3)` to the stem.
pub fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    let mut candidate = dir.join(format!("{stem}.wav"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({n}).wav"));
        n += 1;
    }
    candidate
}

/// `0:07`, `12:34`, `1:02:03`.
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// `0:00.0`, `1:23.4`: the recording clock, with tenths.
pub fn format_elapsed(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).floor() as u64;
    let (hours, minutes, secs) = (tenths / 36000, (tenths % 36000) / 600, (tenths % 600) as f64 / 10.0);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:04.1}")
    } else {
        format!("{minutes}:{secs:04.1}")
    }
}

pub fn local_time(modified: SystemTime) -> DateTime<Local> {
    modified.into()
}

/// `14:03`, `Yesterday 14:03`, or `2026-11-02 14:03`. The today and
/// yesterday words come translated from the caller.
pub fn format_date(modified: SystemTime, today: &str, yesterday: &str) -> String {
    let time = local_time(modified);
    let date = time.date_naive();
    let now = Local::now();
    let days = (now.date_naive() - date).num_days();
    let clock = time.format("%H:%M").to_string();
    if days == 0 {
        format!("{today} {clock}")
    } else if days == 1 {
        format!("{yesterday} {clock}")
    } else if time.year() == now.year() {
        time.format("%b %-d, %H:%M").to_string()
    } else {
        time.format("%Y-%m-%d %H:%M").to_string()
    }
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn human_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations_at_each_scale() {
        assert_eq!(format_duration(7.4), "0:07");
        assert_eq!(format_duration(754.0), "12:34");
        assert_eq!(format_duration(3723.0), "1:02:03");
        assert_eq!(format_elapsed(0.0), "0:00.0");
        assert_eq!(format_elapsed(83.46), "1:23.4");
        assert_eq!(format_elapsed(3723.4), "1:02:03.4");
    }

    #[test]
    fn names_new_recordings_by_the_clock() {
        use chrono::TimeZone;
        let now = Local.with_ymd_and_hms(2026, 12, 5, 14, 3, 22).unwrap();
        assert_eq!(new_recording_stem(now), "Recording 2026-12-05 14-03-22");
    }

    #[test]
    fn never_reuses_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let first = unique_path(dir.path(), "Recording");
        std::fs::write(&first, b"x").unwrap();
        let second = unique_path(dir.path(), "Recording");
        assert_ne!(first, second);
        assert!(second.ends_with("Recording (2).wav"));
    }

    #[test]
    fn scans_only_wav_files_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.path().join("b.wav"), spec).unwrap();
        for _ in 0..8000 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
        std::fs::write(dir.path().join("a.part"), b"x").unwrap();
        std::fs::write(dir.path().join("note.txt"), b"x").unwrap();

        let found = scan(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "b");
        assert!((found[0].duration.unwrap() - 1.0).abs() < 0.01);
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(3_145_728), "3.0 MB");
    }
}
