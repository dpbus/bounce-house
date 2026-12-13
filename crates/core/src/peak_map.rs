use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::units::SampleRate;

mod scan;

pub use scan::{PeakScan, ScanStatus};

/// Resolution of a saved peak map: enough to draw a multi-hour
/// recording across any terminal width, small enough to keep (40 bytes
/// a second, under 600 KB for four hours).
const PEAKS_PER_SECOND: u32 = 10;

const MAGIC: &[u8; 4] = b"BHPK";
/// Version 1 held one map for all tracks together; 2 holds one per
/// track.
const FORMAT_VERSION: u32 = 2;
/// magic + version + bucket_samples + track count
const HEADER_LEN: usize = 4 + 4 + 4 + 4;
/// input index + peak count
const TRACK_HEADER_LEN: usize = 4 + 8;

/// Peak level of one track of a recording, one value per fixed-size
/// bucket of samples, in recording-relative time.
#[derive(Clone, Debug, PartialEq)]
pub struct PeakMap {
    bucket_samples: u32,
    peaks: Vec<f32>,
}

impl PeakMap {
    pub fn new(sample_rate: SampleRate) -> Self {
        Self {
            bucket_samples: (sample_rate.0 / PEAKS_PER_SECOND).max(1),
            peaks: Vec::new(),
        }
    }

    pub fn bucket_samples(&self) -> u32 {
        self.bucket_samples
    }

    pub fn peaks(&self) -> &[f32] {
        &self.peaks
    }

    /// Frames covered by the completed buckets.
    pub fn covered_samples(&self) -> u64 {
        self.peaks.len() as u64 * self.bucket_samples as u64
    }

    /// Loudest peak across `samples`, or `None` if no completed bucket
    /// overlaps it.
    pub fn peak_between(&self, samples: std::ops::Range<u64>) -> Option<f32> {
        let size = self.bucket_samples as u64;
        let first = (samples.start / size) as usize;
        let last = samples.end.div_ceil(size) as usize;
        self.peaks
            .get(first..last.min(self.peaks.len()))?
            .iter()
            .copied()
            .reduce(f32::max)
    }
}

/// A recording's peaks, one `PeakMap` per track in the session's track
/// order, each tagged with its input's index. Drives the review
/// waveforms, and is saved as one file beside the session.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionPeaks {
    tracks: Vec<(u16, PeakMap)>,
}

impl SessionPeaks {
    /// Empty maps for the tracks of `indexes`, to fill as they're read.
    pub fn new(sample_rate: SampleRate, indexes: &[u16]) -> Self {
        Self::from_tracks(
            indexes
                .iter()
                .map(|&i| (i, PeakMap::new(sample_rate)))
                .collect(),
        )
    }

    pub fn from_tracks(tracks: Vec<(u16, PeakMap)>) -> Self {
        Self { tracks }
    }

    /// The map for input `index`'s track, if it was recorded.
    pub fn track(&self, index: u16) -> Option<&PeakMap> {
        self.tracks
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, m)| m)
    }

    /// Forgets input `index`'s track.
    pub fn remove(&mut self, index: u16) {
        self.tracks.retain(|(i, _)| *i != index);
    }

    /// Frames covered by the longest track's completed buckets.
    pub fn covered_samples(&self) -> u64 {
        self.tracks
            .iter()
            .map(|(_, m)| m.covered_samples())
            .max()
            .unwrap_or(0)
    }

    /// Loudest peak of any track across `samples`, or `None` if no
    /// track has a completed bucket there.
    pub fn peak_between(&self, samples: std::ops::Range<u64>) -> Option<f32> {
        self.tracks
            .iter()
            .filter_map(|(_, m)| m.peak_between(samples.clone()))
            .reduce(f32::max)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bucket_samples = self.tracks.first().map_or(1, |(_, m)| m.bucket_samples);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes.extend_from_slice(&bucket_samples.to_le_bytes());
        bytes.extend_from_slice(&(self.tracks.len() as u32).to_le_bytes());
        for (index, map) in &self.tracks {
            bytes.extend_from_slice(&u32::from(*index).to_le_bytes());
            bytes.extend_from_slice(&(map.peaks.len() as u64).to_le_bytes());
            for peak in &map.peaks {
                bytes.extend_from_slice(&peak.to_le_bytes());
            }
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        // Write-then-rename so a crash never leaves a half-written file.
        let tmp = path.with_extension("peaks.tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, path)
    }

    /// Reads the peaks saved at `path`, which must hold exactly the
    /// tracks of `indexes`, in that order.
    pub fn load(path: &Path, indexes: &[u16]) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let (header, mut body) = bytes
            .split_at_checked(HEADER_LEN)
            .ok_or_else(|| invalid("peak map too short"))?;
        if &header[0..4] != MAGIC {
            return Err(invalid("not a peak map file"));
        }
        if u32_at(header, 4) != FORMAT_VERSION {
            return Err(invalid("unsupported peak map version"));
        }
        let bucket_samples = u32_at(header, 8);
        if bucket_samples == 0 || u32_at(header, 12) as usize != indexes.len() {
            return Err(invalid("peak map doesn't match the session"));
        }
        let mut tracks = Vec::with_capacity(indexes.len());
        for &expected in indexes {
            let (track_header, rest) = body
                .split_at_checked(TRACK_HEADER_LEN)
                .ok_or_else(|| invalid("peak map is corrupt"))?;
            if u32_at(track_header, 0) != u32::from(expected) {
                return Err(invalid("peak map doesn't match the session"));
            }
            let count = u64::from_le_bytes(track_header[4..12].try_into().unwrap()) as usize;
            let (peak_bytes, rest) = count
                .checked_mul(4)
                .and_then(|len| rest.split_at_checked(len))
                .ok_or_else(|| invalid("peak map is corrupt"))?;
            let (chunks, _) = peak_bytes.as_chunks::<4>();
            let peaks = chunks.iter().map(|b| f32::from_le_bytes(*b)).collect();
            tracks.push((
                expected,
                PeakMap {
                    bucket_samples,
                    peaks,
                },
            ));
            body = rest;
        }
        if !body.is_empty() {
            return Err(invalid("peak map is corrupt"));
        }
        Ok(Self { tracks })
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Builds a track's `PeakMap` one frame at a time, so the disk writer
/// (while recording) and the WAV scanner (for older sessions) share one
/// path.
pub struct PeakMapBuilder {
    peak_map: PeakMap,
    bucket_peak: f32,
    frames_in_bucket: u32,
}

impl PeakMapBuilder {
    pub fn new(sample_rate: SampleRate) -> Self {
        Self {
            peak_map: PeakMap::new(sample_rate),
            bucket_peak: 0.0,
            frames_in_bucket: 0,
        }
    }

    /// Feeds one frame's sample.
    pub fn push(&mut self, frame_peak: f32) {
        self.bucket_peak = self.bucket_peak.max(frame_peak.abs());
        self.frames_in_bucket += 1;
        if self.frames_in_bucket == self.peak_map.bucket_samples {
            self.close_bucket();
        }
    }

    /// Completed buckets so far; a partial final bucket only appears
    /// after `finish`.
    pub fn peak_map(&self) -> &PeakMap {
        &self.peak_map
    }

    /// Closes any partial final bucket and returns the result.
    pub fn finish(mut self) -> PeakMap {
        if self.frames_in_bucket > 0 {
            self.close_bucket();
        }
        self.peak_map
    }

    fn close_bucket(&mut self) {
        self.peak_map.peaks.push(self.bucket_peak);
        self.bucket_peak = 0.0;
        self.frames_in_bucket = 0;
    }
}

/// A finished recording's peaks, either read from its saved file or
/// still being scanned from its tracks.
pub enum ReviewPeaks {
    Saved(SessionPeaks),
    Scanning(PeakScan),
}

impl ReviewPeaks {
    /// Loads the peaks saved at `path`, or scans `tracks` (and saves
    /// the result there) when they're missing, unreadable or for other
    /// tracks.
    pub fn open(path: PathBuf, tracks: Vec<(u16, PathBuf)>, sample_rate: SampleRate) -> Self {
        let indexes: Vec<u16> = tracks.iter().map(|(i, _)| *i).collect();
        match SessionPeaks::load(&path, &indexes) {
            Ok(peaks) => Self::Saved(peaks),
            Err(_) => Self::Scanning(PeakScan::start(tracks, sample_rate, path)),
        }
    }

    pub fn poll(&mut self) {
        if let Self::Scanning(scan) = self {
            scan.poll();
        }
    }

    pub fn peaks(&self) -> &SessionPeaks {
        match self {
            Self::Saved(peaks) => peaks,
            Self::Scanning(scan) => scan.peaks(),
        }
    }

    pub fn status(&self) -> ScanStatus {
        match self {
            Self::Saved(_) => ScanStatus::Done,
            Self::Scanning(scan) => scan.status(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// 10 samples per bucket, so tests stay readable.
    const RATE: SampleRate = SampleRate(100);

    fn built(samples: &[f32]) -> PeakMap {
        let mut builder = PeakMapBuilder::new(RATE);
        for &f in samples {
            builder.push(f);
        }
        builder.finish()
    }

    #[test]
    fn buckets_hold_a_tenth_of_a_second() {
        assert_eq!(PeakMap::new(SampleRate(48_000)).bucket_samples(), 4_800);
        assert_eq!(PeakMap::new(RATE).bucket_samples(), 10);
    }

    #[test]
    fn builder_keeps_the_loudest_magnitude_per_bucket() {
        let mut samples = vec![0.1; 10];
        samples[3] = -0.8;
        samples.extend([0.2; 10]);
        assert_eq!(built(&samples).peaks(), &[0.8, 0.2]);
    }

    #[test]
    fn finish_closes_a_partial_bucket() {
        assert_eq!(built(&[0.5; 13]).peaks(), &[0.5, 0.5]);
    }

    #[test]
    fn peak_map_shows_only_completed_buckets_while_building() {
        let mut builder = PeakMapBuilder::new(RATE);
        for _ in 0..15 {
            builder.push(0.3);
        }
        assert_eq!(builder.peak_map().peaks(), &[0.3]);
        assert_eq!(builder.peak_map().covered_samples(), 10);
    }

    #[test]
    fn peak_between_takes_the_max_of_overlapping_buckets() {
        let peak_map = built(&[[0.1; 10], [0.9; 10], [0.4; 10]].concat());
        assert_eq!(peak_map.peak_between(0..10), Some(0.1));
        assert_eq!(peak_map.peak_between(5..15), Some(0.9));
        assert_eq!(peak_map.peak_between(20..30), Some(0.4));
        assert_eq!(peak_map.peak_between(30..40), None);
    }

    fn two_tracks() -> SessionPeaks {
        SessionPeaks::from_tracks(vec![
            (0, built(&[[0.1; 10], [0.9; 10]].concat())),
            (3, built(&[0.4; 30])),
        ])
    }

    #[test]
    fn session_peaks_combine_their_tracks() {
        let peaks = two_tracks();
        assert_eq!(peaks.peak_between(0..10), Some(0.4));
        assert_eq!(peaks.peak_between(10..20), Some(0.9));
        assert_eq!(peaks.peak_between(30..40), None);
        assert_eq!(peaks.covered_samples(), 30);
        assert_eq!(peaks.track(3).unwrap().peaks(), &[0.4, 0.4, 0.4]);
        assert!(peaks.track(1).is_none());
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");

        two_tracks().save(&path).unwrap();

        assert_eq!(SessionPeaks::load(&path, &[0, 3]).unwrap(), two_tracks());
    }

    #[test]
    fn a_removed_track_leaves_the_others() {
        let mut peaks = two_tracks();
        peaks.remove(0);
        assert!(peaks.track(0).is_none());
        assert!(peaks.track(3).is_some());
    }

    #[test]
    fn load_rejects_peaks_for_other_tracks() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        two_tracks().save(&path).unwrap();

        for indexes in [&[0, 2][..], &[3, 0], &[0], &[0, 3, 4]] {
            let err = SessionPeaks::load(&path, indexes).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn load_rejects_files_that_arent_peak_maps() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        for bytes in [&b"nope"[..], &[0u8; HEADER_LEN][..]] {
            std::fs::write(&path, bytes).unwrap();
            let err = SessionPeaks::load(&path, &[]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn load_rejects_the_combined_version_1_format() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        let mut bytes = Vec::from(&MAGIC[..]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&0.5f32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();

        assert!(SessionPeaks::load(&path, &[0]).is_err());
    }

    fn write_wav(path: &Path, samples: &[f32]) -> PathBuf {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE.0,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for &s in samples {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();
        path.to_path_buf()
    }

    fn wait_until_done(peaks: &mut ReviewPeaks) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while peaks.status() == ScanStatus::Scanning {
            assert!(std::time::Instant::now() < deadline, "scan never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
            peaks.poll();
        }
    }

    #[test]
    fn review_peaks_uses_the_saved_map_when_there_is_one() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        two_tracks().save(&path).unwrap();
        let tracks = vec![(0, dir.path().join("a.wav")), (3, dir.path().join("b.wav"))];

        let peaks = ReviewPeaks::open(path, tracks, RATE);

        assert!(matches!(peaks, ReviewPeaks::Saved(_)));
        assert_eq!(peaks.status(), ScanStatus::Done);
        assert_eq!(peaks.peaks(), &two_tracks());
    }

    #[test]
    fn review_peaks_scans_the_tracks_when_nothing_is_saved() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        let track = write_wav(&dir.path().join("a.wav"), &[0.4; 20]);

        let mut peaks = ReviewPeaks::open(path.clone(), vec![(2, track)], RATE);
        assert!(matches!(peaks, ReviewPeaks::Scanning(_)));
        wait_until_done(&mut peaks);

        assert_eq!(peaks.status(), ScanStatus::Done);
        assert_eq!(peaks.peaks().track(2).unwrap().peaks(), &[0.4, 0.4]);
        assert!(path.exists(), "next open loads instead of scanning");
    }

    #[test]
    fn review_peaks_rescans_over_a_corrupt_save() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        std::fs::write(&path, b"garbage").unwrap();
        let track = write_wav(&dir.path().join("a.wav"), &[0.2; 10]);

        let mut peaks = ReviewPeaks::open(path.clone(), vec![(0, track)], RATE);
        wait_until_done(&mut peaks);

        assert_eq!(peaks.peaks().track(0).unwrap().peaks(), &[0.2]);
        let saved = SessionPeaks::load(&path, &[0]).unwrap();
        assert_eq!(saved.track(0).unwrap().peaks(), &[0.2]);
    }

    #[test]
    fn load_rejects_an_absurd_peak_count() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        let mut bytes = Vec::from(&MAGIC[..]);
        bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&u64::MAX.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();

        let err = SessionPeaks::load(&path, &[0]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn load_rejects_a_truncated_body() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("waveform.peaks");
        two_tracks().save(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 2]).unwrap();
        assert!(SessionPeaks::load(&path, &[0, 3]).is_err());
    }
}
