use std::fs::File;
use std::io::BufReader;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hound::{WavIntoSamples, WavReader};

use crate::audio::levels::{LevelObservation, MAX_CHANNELS};

/// Frames per level observation: about 10 ms at 48 kHz.
const LEVEL_BLOCK_FRAMES: u32 = 512;
/// Observations the UI can fall behind by before new ones are dropped.
const LEVEL_BUFFER_CAPACITY: usize = 256;

pub struct TrackReader {
    stop_signal: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    played: Arc<AtomicU64>,
    levels: rtrb::Consumer<LevelObservation>,
    reader_thread: Option<JoinHandle<()>>,
}

impl TrackReader {
    /// Mixes the tracks down over `range` (recording-relative samples)
    /// and feeds the result to `producer`.
    pub fn start(
        producer: rtrb::Producer<f32>,
        output_channel_count: u16,
        track_paths: Vec<PathBuf>,
        range: Range<u64>,
    ) -> Self {
        let stop_signal = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let played = Arc::new(AtomicU64::new(0));
        let (levels_producer, levels) = rtrb::RingBuffer::new(LEVEL_BUFFER_CAPACITY);
        let reader_thread = {
            let stop_signal = stop_signal.clone();
            let finished = finished.clone();
            let played = played.clone();
            thread::spawn(move || {
                let reader = DiskReader {
                    producer,
                    out_channels: output_channel_count as usize,
                    stop_signal,
                    pushed: 0,
                    played,
                    levels: levels_producer,
                    track_peaks: vec![0.0; track_paths.len()],
                    block_frames: 0,
                    range_start: range.start,
                };
                reader.run(&track_paths, range);
                finished.store(true, Ordering::Release);
            })
        };
        TrackReader {
            stop_signal,
            finished,
            played,
            levels,
            reader_thread: Some(reader_thread),
        }
    }

    /// True once the whole range has been read *and* the output has
    /// played it, so callers can stop without cutting off the tail.
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Frames the output has taken so far: pushed, less what's still
    /// queued. Lags the speaker only by the device's own buffer.
    pub fn played_frames(&self) -> u64 {
        self.played.load(Ordering::Relaxed)
    }

    /// Each track's peak per block, tagged with the recording-relative
    /// sample the block ends at. Runs ahead of the speaker by the
    /// output's buffer.
    pub fn levels(&mut self) -> &mut rtrb::Consumer<LevelObservation> {
        &mut self.levels
    }
}

impl Drop for TrackReader {
    fn drop(&mut self) {
        self.stop_signal.store(true, Ordering::Relaxed);
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }
}

struct DiskReader {
    producer: rtrb::Producer<f32>,
    out_channels: usize,
    stop_signal: Arc<AtomicBool>,
    /// Frames pushed so far.
    pushed: u64,
    played: Arc<AtomicU64>,
    levels: rtrb::Producer<LevelObservation>,
    /// Loudest sample per track in the block being read.
    track_peaks: Vec<f32>,
    block_frames: u32,
    range_start: u64,
}

impl DiskReader {
    fn run(mut self, track_paths: &[PathBuf], range: Range<u64>) {
        let mut streams: Vec<TrackStream> = track_paths
            .iter()
            .map(|p| TrackStream::open(p, range.start))
            .collect();
        let mut samples_left = range.end.saturating_sub(range.start);

        while samples_left > 0 && !self.stopped() {
            while samples_left > 0 && self.producer.slots() >= self.out_channels {
                let Some(sum) = mix_one_frame(&mut streams, &mut self.track_peaks) else {
                    samples_left = 0;
                    break;
                };
                for _ in 0..self.out_channels {
                    self.producer.push(sum).expect("Failed to push to producer");
                }
                samples_left -= 1;
                self.pushed += 1;
                self.block_frames += 1;
                if self.block_frames == LEVEL_BLOCK_FRAMES {
                    self.publish_levels();
                }
            }
            self.publish_played();
            thread::sleep(Duration::from_millis(10));
        }

        if self.block_frames > 0 {
            self.publish_levels();
        }
        self.wait_for_output_to_drain();
    }

    /// Sends the block's peaks, or drops them if the UI is behind.
    fn publish_levels(&mut self) {
        let mut channel_peaks = [0.0; MAX_CHANNELS];
        for (slot, peak) in channel_peaks.iter_mut().zip(&mut self.track_peaks) {
            *slot = std::mem::take(peak);
        }
        let _ = self.levels.push(LevelObservation {
            sample: self.range_start + self.pushed,
            channel_peaks,
        });
        self.block_frames = 0;
    }

    /// The output still holds up to a buffer's worth of audio after the
    /// last push; wait for it so "finished" means the listener heard it.
    fn wait_for_output_to_drain(&self) {
        let capacity = self.producer.buffer().capacity();
        while self.producer.slots() < capacity && !self.stopped() {
            self.publish_played();
            thread::sleep(Duration::from_millis(10));
        }
        self.publish_played();
    }

    fn publish_played(&self) {
        let capacity = self.producer.buffer().capacity();
        let queued = (capacity - self.producer.slots()) / self.out_channels;
        let played = self.pushed.saturating_sub(queued as u64);
        self.played.store(played, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stop_signal.load(Ordering::Relaxed)
    }
}

fn mix_one_frame(streams: &mut [TrackStream], peaks: &mut [f32]) -> Option<f32> {
    let mut sum = 0.0_f32;
    let mut any_active = false;
    for (stream, peak) in streams.iter_mut().zip(peaks) {
        if let Some(sample) = stream.next_sample() {
            sum += sample;
            *peak = peak.max(sample.abs());
            any_active = true;
        }
    }
    any_active.then_some(sum)
}

/// One track's samples, or `None` once it has run out.
struct TrackStream {
    samples: Option<WavIntoSamples<BufReader<File>, f32>>,
}

impl TrackStream {
    /// Opens `path` positioned at `start_sample`. A missing or unreadable
    /// file plays as silence rather than stopping the other tracks.
    fn open(path: &Path, start_sample: u64) -> Self {
        let samples = WavReader::open(path).ok().and_then(|mut reader| {
            reader.seek(u32::try_from(start_sample).ok()?).ok()?;
            Some(reader.into_samples())
        });
        TrackStream { samples }
    }

    fn next_sample(&mut self) -> Option<f32> {
        match self.samples.as_mut()?.next() {
            Some(Ok(sample)) => Some(sample),
            Some(Err(_)) | None => {
                self.samples = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};
    use tempfile::tempdir;

    const ALL: Range<u64> = 0..u64::MAX;

    fn write_mono_wav(path: &Path, samples: &[f32]) {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for &s in samples {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn drain_wait() {
        // Reader sleeps 10ms between fills; two cycles is enough to catch up.
        thread::sleep(Duration::from_millis(30));
    }

    /// Polls `cond` for up to a second, so timing-sensitive assertions
    /// don't flake on a busy machine.
    fn eventually(cond: impl Fn() -> bool) -> bool {
        (0..100).any(|_| {
            thread::sleep(Duration::from_millis(10));
            cond()
        })
    }

    fn drain_consumer(consumer: &mut rtrb::Consumer<f32>) -> Vec<f32> {
        let mut out = Vec::new();
        while let Ok(s) = consumer.pop() {
            out.push(s);
        }
        out
    }

    #[test]
    fn single_track_duplicates_mono_to_stereo() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2, 0.3]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![path], ALL);

        drain_wait();
        drop(reader);

        assert_eq!(
            drain_consumer(&mut consumer),
            vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3]
        );
    }

    #[test]
    fn two_tracks_are_summed_per_frame() {
        let dir = tempdir().unwrap();
        let a = dir.path().join("a.wav");
        let b = dir.path().join("b.wav");
        write_mono_wav(&a, &[0.5, 0.5, 0.5]);
        write_mono_wav(&b, &[0.25, 0.25, 0.25]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![a, b], ALL);

        drain_wait();
        drop(reader);

        assert_eq!(
            drain_consumer(&mut consumer),
            vec![0.75, 0.75, 0.75, 0.75, 0.75, 0.75]
        );
    }

    #[test]
    fn shorter_track_drops_out_longer_continues() {
        let dir = tempdir().unwrap();
        let short = dir.path().join("short.wav");
        let long = dir.path().join("long.wav");
        write_mono_wav(&short, &[1.0]);
        write_mono_wav(&long, &[0.1, 0.2, 0.3]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![short, long], ALL);

        drain_wait();
        drop(reader);

        // Frame 0: 1.0 + 0.1 = 1.1; frame 1: 0.2; frame 2: 0.3.
        assert_eq!(
            drain_consumer(&mut consumer),
            vec![1.1, 1.1, 0.2, 0.2, 0.3, 0.3]
        );
    }

    #[test]
    fn mono_output_writes_one_sample_per_frame() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.4, 0.5]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 1, vec![path], ALL);

        drain_wait();
        drop(reader);

        assert_eq!(drain_consumer(&mut consumer), vec![0.4, 0.5]);
    }

    #[test]
    fn drop_completes_when_producer_is_full() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        // Long enough that the reader can't drain it before drop fires.
        let samples: Vec<f32> = (0..10_000).map(|i| i as f32).collect();
        write_mono_wav(&path, &samples);

        let (producer, _consumer) = rtrb::RingBuffer::<f32>::new(64);
        let reader = TrackReader::start(producer, 2, vec![path], ALL);

        // Don't drain; producer fills and reader sleeps. Drop should
        // wake it and join without hanging.
        drop(reader);
    }

    #[test]
    fn range_starts_mid_file_and_stops_at_its_end() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2, 0.3, 0.4, 0.5]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![path], 1..3);

        drain_wait();
        drop(reader);

        assert_eq!(drain_consumer(&mut consumer), vec![0.2, 0.2, 0.3, 0.3]);
    }

    #[test]
    fn range_past_end_of_file_produces_nothing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![path], 10..20);

        assert!(eventually(|| reader.is_finished()));
        drop(reader);
        assert!(drain_consumer(&mut consumer).is_empty());
    }

    #[test]
    fn missing_track_is_silent_and_the_rest_still_play() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2]);
        let missing = dir.path().join("gone.wav");

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 1, vec![missing, path], ALL);

        drain_wait();
        assert_eq!(drain_consumer(&mut consumer), vec![0.1, 0.2]);
        assert!(eventually(|| reader.is_finished()));
    }

    #[test]
    fn played_counts_frames_the_output_has_taken() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2, 0.3, 0.4]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![path], ALL);
        drain_wait();
        assert_eq!(reader.played_frames(), 0, "nothing taken yet");

        consumer.pop().unwrap();
        consumer.pop().unwrap();
        assert!(eventually(|| reader.played_frames() == 1));
        drain_consumer(&mut consumer);
        assert!(eventually(|| reader.played_frames() == 4));
    }

    #[test]
    fn levels_give_each_tracks_peak_per_block() {
        let dir = tempdir().unwrap();
        let quiet = dir.path().join("quiet.wav");
        let loud = dir.path().join("loud.wav");
        let frames = LEVEL_BLOCK_FRAMES as usize + 10;
        write_mono_wav(&quiet, &vec![0.1; frames]);
        let mut loud_samples = vec![0.0; frames];
        loud_samples[3] = -0.8;
        loud_samples[frames - 1] = 0.5;
        write_mono_wav(&loud, &loud_samples);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(frames * 4);
        let mut reader = TrackReader::start(producer, 1, vec![quiet, loud], 0..u64::MAX);
        drain_wait();
        drain_consumer(&mut consumer);
        assert!(eventually(|| reader.is_finished()));

        let first = reader.levels().pop().expect("a full block");
        assert_eq!(first.sample, u64::from(LEVEL_BLOCK_FRAMES));
        assert_eq!(&first.channel_peaks[..2], &[0.1, 0.8]);
        let rest = reader.levels().pop().expect("the last partial block");
        assert_eq!(rest.sample, frames as u64);
        assert_eq!(&rest.channel_peaks[..2], &[0.1, 0.5]);
    }

    #[test]
    fn finishes_when_every_track_is_missing() {
        let dir = tempdir().unwrap();
        let (producer, _consumer) = rtrb::RingBuffer::<f32>::new(1024);

        let reader = TrackReader::start(producer, 2, vec![dir.path().join("gone.wav")], ALL);

        assert!(eventually(|| reader.is_finished()));
    }

    #[test]
    fn finished_waits_for_output_to_drain() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_mono_wav(&path, &[0.1, 0.2]);

        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(1024);
        let reader = TrackReader::start(producer, 2, vec![path], ALL);

        drain_wait();
        assert!(!reader.is_finished(), "samples still waiting to play");

        drain_consumer(&mut consumer);
        assert!(eventually(|| reader.is_finished()));
    }
}
