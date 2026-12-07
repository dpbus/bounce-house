use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use hound::{WavIntoSamples, WavReader};

use super::{PeakMap, PeakMapBuilder};
use crate::units::SampleRate;

/// New peaks reach the main thread every 10 seconds of audio scanned.
const BATCH_PEAKS: usize = 10 * super::PEAKS_PER_SECOND as usize;

type Samples = WavIntoSamples<BufReader<File>, f32>;

enum ScanEvent {
    Peaks(Vec<f32>),
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanStatus {
    Scanning,
    Done,
    Failed,
}

/// Builds a peak map from a session's WAVs on a background thread, for
/// sessions recorded without one. The map fills in from the start as
/// the scan goes, and is saved once complete. Dropping it cancels.
pub struct PeakScan {
    peak_map: PeakMap,
    status: ScanStatus,
    events: Receiver<ScanEvent>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PeakScan {
    pub fn start(tracks: Vec<PathBuf>, sample_rate: SampleRate, save_to: PathBuf) -> Self {
        let (tx, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                let event = match scan(&tracks, sample_rate, &tx, &cancel) {
                    Ok(Some(peak_map)) => {
                        // Unsaved just means the next open scans again.
                        let _ = peak_map.save(&save_to);
                        ScanEvent::Done
                    }
                    Ok(None) => return,
                    Err(_) => ScanEvent::Failed,
                };
                let _ = tx.send(event);
            })
        };
        Self {
            peak_map: PeakMap::new(sample_rate),
            status: ScanStatus::Scanning,
            events,
            cancel,
            thread: Some(thread),
        }
    }

    /// Takes in whatever the scan has produced since the last call.
    pub fn poll(&mut self) {
        for event in self.events.try_iter() {
            match event {
                ScanEvent::Peaks(peaks) => self.peak_map.peaks.extend(peaks),
                ScanEvent::Done => self.status = ScanStatus::Done,
                ScanEvent::Failed => self.status = ScanStatus::Failed,
            }
        }
    }

    /// The peaks received so far, from the start of the recording.
    pub fn peak_map(&self) -> &PeakMap {
        &self.peak_map
    }

    pub fn status(&self) -> ScanStatus {
        self.status
    }
}

impl Drop for PeakScan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads every track a bucket at a time. `Ok(None)` if cancelled.
fn scan(
    tracks: &[PathBuf],
    sample_rate: SampleRate,
    tx: &Sender<ScanEvent>,
    cancel: &AtomicBool,
) -> hound::Result<Option<PeakMap>> {
    let mut readers = tracks
        .iter()
        .map(|path| Ok(WavReader::open(path)?.into_samples::<f32>()))
        .collect::<hound::Result<Vec<_>>>()?;
    let mut builder = PeakMapBuilder::new(sample_rate);
    let mut frame_peaks = vec![0.0; builder.peak_map().bucket_samples() as usize];
    let mut sent = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let frames = read_frame_peaks(&mut readers, &mut frame_peaks)?;
        for &peak in &frame_peaks[..frames] {
            builder.push(peak);
        }
        if frames < frame_peaks.len() {
            break;
        }
        if builder.peak_map().peaks().len() - sent >= BATCH_PEAKS {
            sent = send_new_peaks(builder.peak_map(), sent, tx);
        }
    }
    let peak_map = builder.finish();
    send_new_peaks(&peak_map, sent, tx);
    Ok(Some(peak_map))
}

/// Fills `frame_peaks` with each frame's loudest sample across all
/// tracks. Returns how many frames the longest track still had.
fn read_frame_peaks(readers: &mut [Samples], frame_peaks: &mut [f32]) -> hound::Result<usize> {
    frame_peaks.fill(0.0);
    let mut longest = 0;
    for samples in readers.iter_mut() {
        let mut read = 0;
        for (slot, sample) in frame_peaks.iter_mut().zip(samples.by_ref()) {
            *slot = slot.max(sample?.abs());
            read += 1;
        }
        longest = longest.max(read);
    }
    Ok(longest)
}

/// Sends the peaks after `sent`, returning the new count sent.
fn send_new_peaks(peak_map: &PeakMap, sent: usize, tx: &Sender<ScanEvent>) -> usize {
    let peaks = peak_map.peaks();
    if peaks.len() > sent {
        let _ = tx.send(ScanEvent::Peaks(peaks[sent..].to_vec()));
    }
    peaks.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};
    use std::path::Path;
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    /// 10 frames per bucket, so tests stay readable.
    const RATE: SampleRate = SampleRate(100);

    fn write_wav(path: &Path, samples: &[f32]) -> PathBuf {
        let spec = WavSpec {
            channels: 1,
            sample_rate: RATE.0,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for &s in samples {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();
        path.to_path_buf()
    }

    fn wait_for_scan(scan: &mut PeakScan) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while scan.status() == ScanStatus::Scanning {
            assert!(Instant::now() < deadline, "scan never finished");
            thread::sleep(Duration::from_millis(5));
            scan.poll();
        }
    }

    #[test]
    fn keeps_the_loudest_track_per_bucket() {
        let dir = tempdir().unwrap();
        let quiet = write_wav(&dir.path().join("a.wav"), &[0.2; 20]);
        let loud_later = write_wav(&dir.path().join("b.wav"), &[[-0.1; 10], [0.7; 10]].concat());

        let mut scan = PeakScan::start(vec![quiet, loud_later], RATE, dir.path().join("s.peaks"));
        wait_for_scan(&mut scan);

        assert_eq!(scan.status(), ScanStatus::Done);
        assert_eq!(scan.peak_map().peaks(), &[0.2, 0.7]);
    }

    #[test]
    fn runs_to_the_end_of_the_longest_track() {
        let dir = tempdir().unwrap();
        let short = write_wav(&dir.path().join("a.wav"), &[0.5; 10]);
        let long = write_wav(&dir.path().join("b.wav"), &[0.1; 25]);

        let mut scan = PeakScan::start(vec![short, long], RATE, dir.path().join("s.peaks"));
        wait_for_scan(&mut scan);

        assert_eq!(scan.peak_map().peaks(), &[0.5, 0.1, 0.1]);
    }

    #[test]
    fn saves_the_finished_map() {
        let dir = tempdir().unwrap();
        let track = write_wav(&dir.path().join("a.wav"), &[0.3; 30]);
        let save_to = dir.path().join("s.peaks");

        let mut scan = PeakScan::start(vec![track], RATE, save_to.clone());
        wait_for_scan(&mut scan);

        assert_eq!(&PeakMap::load(&save_to).unwrap(), scan.peak_map());
    }

    #[test]
    fn missing_track_fails_without_saving() {
        let dir = tempdir().unwrap();
        let save_to = dir.path().join("s.peaks");

        let mut scan = PeakScan::start(vec![dir.path().join("gone.wav")], RATE, save_to.clone());
        wait_for_scan(&mut scan);

        assert_eq!(scan.status(), ScanStatus::Failed);
        assert!(!save_to.exists());
    }

    #[test]
    fn sends_peaks_in_batches_as_it_goes() {
        let dir = tempdir().unwrap();
        let buckets = BATCH_PEAKS * 2 + 5;
        let track = write_wav(&dir.path().join("a.wav"), &vec![0.4; buckets * 10]);
        let (tx, rx) = mpsc::channel();

        let result = scan(&[track], RATE, &tx, &AtomicBool::new(false)).unwrap();

        let batches: Vec<Vec<f32>> = rx
            .try_iter()
            .map(|event| match event {
                ScanEvent::Peaks(peaks) => peaks,
                _ => panic!("scan() only sends peaks"),
            })
            .collect();
        assert!(batches.len() > 1, "progress arrives before the end");
        assert_eq!(batches.concat(), result.unwrap().peaks());
    }

    #[test]
    fn stops_when_cancelled() {
        let dir = tempdir().unwrap();
        let track = write_wav(&dir.path().join("a.wav"), &[0.4; 100]);
        let (tx, _rx) = mpsc::channel();

        let result = scan(&[track], RATE, &tx, &AtomicBool::new(true)).unwrap();

        assert!(result.is_none());
    }
}
