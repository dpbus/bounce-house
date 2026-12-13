use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use hound::{WavIntoSamples, WavReader};

use super::{PeakMap, PeakMapBuilder, SessionPeaks};
use crate::units::SampleRate;

/// New peaks reach the main thread every 10 seconds of audio scanned.
const BATCH_PEAKS: usize = 10 * super::PEAKS_PER_SECOND as usize;

type Samples = WavIntoSamples<BufReader<File>, f32>;

enum ScanEvent {
    /// New peaks for each track, in track order.
    Peaks(Vec<Vec<f32>>),
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanStatus {
    Scanning,
    Done,
    Failed,
}

/// Builds a recording's peaks from its WAVs on a background thread, for
/// sessions without them saved. The peaks fill in from the start as the
/// scan goes, and are saved once complete. Dropping it cancels.
pub struct PeakScan {
    peaks: SessionPeaks,
    status: ScanStatus,
    events: Receiver<ScanEvent>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PeakScan {
    /// Scans each input index's track.
    pub fn start(tracks: Vec<(u16, PathBuf)>, sample_rate: SampleRate, save_to: PathBuf) -> Self {
        let indexes: Vec<u16> = tracks.iter().map(|(i, _)| *i).collect();
        let (tx, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                let event = match scan(&tracks, sample_rate, &tx, &cancel) {
                    Ok(Some(peaks)) => {
                        // Unsaved just means the next open scans again.
                        let _ = peaks.save(&save_to);
                        ScanEvent::Done
                    }
                    Ok(None) => return,
                    Err(_) => ScanEvent::Failed,
                };
                let _ = tx.send(event);
            })
        };
        Self {
            peaks: SessionPeaks::new(sample_rate, &indexes),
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
                ScanEvent::Peaks(batches) => {
                    for ((_, map), batch) in self.peaks.tracks.iter_mut().zip(batches) {
                        map.peaks.extend(batch);
                    }
                }
                ScanEvent::Done => self.status = ScanStatus::Done,
                ScanEvent::Failed => self.status = ScanStatus::Failed,
            }
        }
    }

    /// The peaks received so far, from the start of the recording.
    pub fn peaks(&self) -> &SessionPeaks {
        &self.peaks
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
    tracks: &[(u16, PathBuf)],
    sample_rate: SampleRate,
    tx: &Sender<ScanEvent>,
    cancel: &AtomicBool,
) -> hound::Result<Option<SessionPeaks>> {
    let mut readers = tracks
        .iter()
        .map(|(_, path)| Ok(WavReader::open(path)?.into_samples::<f32>()))
        .collect::<hound::Result<Vec<_>>>()?;
    let mut builders: Vec<PeakMapBuilder> = tracks
        .iter()
        .map(|_| PeakMapBuilder::new(sample_rate))
        .collect();
    let bucket = PeakMap::new(sample_rate).bucket_samples() as usize;
    let mut sent = vec![0; tracks.len()];
    let mut unsent = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if read_bucket(&mut readers, &mut builders, bucket)? < bucket {
            break;
        }
        unsent += 1;
        if unsent >= BATCH_PEAKS {
            let maps: Vec<&PeakMap> = builders.iter().map(|b| b.peak_map()).collect();
            send_new_peaks(&maps, &mut sent, tx);
            unsent = 0;
        }
    }
    let maps: Vec<PeakMap> = builders.into_iter().map(PeakMapBuilder::finish).collect();
    send_new_peaks(&maps.iter().collect::<Vec<_>>(), &mut sent, tx);
    let indexes = tracks.iter().map(|(i, _)| *i);
    Ok(Some(SessionPeaks::from_tracks(indexes.zip(maps).collect())))
}

/// Feeds up to `bucket` frames of each track to its builder. Returns how
/// many frames the longest track still had.
fn read_bucket(
    readers: &mut [Samples],
    builders: &mut [PeakMapBuilder],
    bucket: usize,
) -> hound::Result<usize> {
    let mut longest = 0;
    for (samples, builder) in readers.iter_mut().zip(builders) {
        let mut read = 0;
        for sample in samples.by_ref().take(bucket) {
            builder.push(sample?);
            read += 1;
        }
        longest = longest.max(read);
    }
    Ok(longest)
}

/// Sends each track's peaks past what `sent` counts, and counts them.
fn send_new_peaks(maps: &[&PeakMap], sent: &mut [usize], tx: &Sender<ScanEvent>) {
    let batches = maps
        .iter()
        .zip(sent.iter_mut())
        .map(|(map, sent)| {
            let new = map.peaks()[*sent..].to_vec();
            *sent = map.peaks().len();
            new
        })
        .collect();
    let _ = tx.send(ScanEvent::Peaks(batches));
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
    fn keeps_each_tracks_peaks_apart() {
        let dir = tempdir().unwrap();
        let quiet = write_wav(&dir.path().join("a.wav"), &[0.2; 20]);
        let loud_later = write_wav(&dir.path().join("b.wav"), &[[-0.1; 10], [0.7; 10]].concat());

        let tracks = vec![(0, quiet), (5, loud_later)];
        let mut scan = PeakScan::start(tracks, RATE, dir.path().join("s.peaks"));
        wait_for_scan(&mut scan);

        assert_eq!(scan.status(), ScanStatus::Done);
        assert_eq!(scan.peaks().track(0).unwrap().peaks(), &[0.2, 0.2]);
        assert_eq!(scan.peaks().track(5).unwrap().peaks(), &[0.1, 0.7]);
    }

    #[test]
    fn runs_to_the_end_of_the_longest_track() {
        let dir = tempdir().unwrap();
        let short = write_wav(&dir.path().join("a.wav"), &[0.5; 10]);
        let long = write_wav(&dir.path().join("b.wav"), &[0.1; 25]);

        let tracks = vec![(0, short), (1, long)];
        let mut scan = PeakScan::start(tracks, RATE, dir.path().join("s.peaks"));
        wait_for_scan(&mut scan);

        assert_eq!(scan.peaks().track(0).unwrap().peaks(), &[0.5]);
        assert_eq!(scan.peaks().track(1).unwrap().peaks(), &[0.1, 0.1, 0.1]);
    }

    #[test]
    fn saves_the_finished_map() {
        let dir = tempdir().unwrap();
        let track = write_wav(&dir.path().join("a.wav"), &[0.3; 30]);
        let save_to = dir.path().join("s.peaks");

        let mut scan = PeakScan::start(vec![(4, track)], RATE, save_to.clone());
        wait_for_scan(&mut scan);

        assert_eq!(&SessionPeaks::load(&save_to, &[4]).unwrap(), scan.peaks());
    }

    #[test]
    fn missing_track_fails_without_saving() {
        let dir = tempdir().unwrap();
        let save_to = dir.path().join("s.peaks");

        let mut scan = PeakScan::start(
            vec![(0, dir.path().join("gone.wav"))],
            RATE,
            save_to.clone(),
        );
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

        let result = scan(&[(0, track)], RATE, &tx, &AtomicBool::new(false)).unwrap();

        let batches: Vec<Vec<f32>> = rx
            .try_iter()
            .map(|event| match event {
                ScanEvent::Peaks(mut tracks) => tracks.remove(0),
                _ => panic!("scan() only sends peaks"),
            })
            .collect();
        assert!(batches.len() > 1, "progress arrives before the end");
        assert_eq!(batches.concat(), result.unwrap().track(0).unwrap().peaks());
    }

    #[test]
    fn stops_when_cancelled() {
        let dir = tempdir().unwrap();
        let track = write_wav(&dir.path().join("a.wav"), &[0.4; 100]);
        let (tx, _rx) = mpsc::channel();

        let result = scan(&[(0, track)], RATE, &tx, &AtomicBool::new(true)).unwrap();

        assert!(result.is_none());
    }
}
