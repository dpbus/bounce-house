use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hound::{SampleFormat, WavSpec, WavWriter};

use crate::peak_map::{PeakMapBuilder, SessionPeaks};
use crate::units::SampleRate;

const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// How long `finish` waits for the audio thread to let go of the ring
/// before giving up on it, as when the interface was unplugged.
const RELEASE_TIMEOUT: Duration = Duration::from_millis(500);

/// One output WAV: which interleaved input channel to demux from, and
/// where to write its samples. Caller decides both — DiskWriter just
/// opens the file and routes samples.
pub struct ChannelOutput {
    pub channel: u16,
    pub path: PathBuf,
}

/// How much of a recording is safely on disk. Readers that must not
/// run ahead of the writer wait on it.
#[derive(Clone)]
pub struct Durable(Arc<DurableState>);

struct DurableState {
    samples: AtomicU64,
    finished: AtomicBool,
}

impl Durable {
    fn new() -> Self {
        Durable(Arc::new(DurableState {
            samples: AtomicU64::new(0),
            finished: AtomicBool::new(false),
        }))
    }

    /// True once `sample` is on disk, or once the writer has stopped and
    /// nothing more is coming, even if it never got that far.
    pub fn covers(&self, sample: u64) -> bool {
        self.0.finished.load(Ordering::Acquire) || self.0.samples.load(Ordering::Acquire) >= sample
    }

    fn publish(&self, samples: u64) {
        self.0.samples.store(samples, Ordering::Release);
    }
}

/// Marks the recording finished when the writer thread ends, including
/// by panic.
struct FinishOnDrop(Durable);

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        self.0.0.finished.store(true, Ordering::Release);
    }
}

pub struct DiskWriter {
    durable: Durable,
    stop_signal: Arc<AtomicBool>,
    writer_thread: Option<JoinHandle<SessionPeaks>>,
}

impl DiskWriter {
    /// Caller is responsible for ensuring each output's parent dir
    /// exists. RIFF's u32 size field caps each file at ~4 GB (~5h 47m
    /// at 48 kHz mono float32); past that the writer will fail — not
    /// currently guarded. `total_channel_count` is needed to
    /// demultiplex the interleaved rtrb stream. Each track's peaks are
    /// built along the way; `finish` hands them back.
    pub fn start(
        consumer: rtrb::Consumer<f32>,
        sample_rate: SampleRate,
        total_channel_count: u16,
        outputs: Vec<ChannelOutput>,
    ) -> Self {
        let stop_signal = Arc::new(AtomicBool::new(false));
        let durable = Durable::new();

        let writer_thread = {
            let stop_signal = stop_signal.clone();
            let durable = durable.clone();
            thread::spawn(move || {
                let _finished = FinishOnDrop(durable.clone());
                write_to_disk(
                    consumer,
                    sample_rate,
                    total_channel_count,
                    outputs,
                    stop_signal,
                    durable,
                )
            })
        };

        DiskWriter {
            durable,
            stop_signal,
            writer_thread: Some(writer_thread),
        }
    }

    pub fn durable(&self) -> Durable {
        self.durable.clone()
    }

    /// Finalizes the WAVs once the producer is dropped and every sample
    /// it pushed is written, and returns the recording's peaks, or
    /// `None` if the writer thread died. A producer still alive after
    /// `RELEASE_TIMEOUT` is abandoned with whatever it has pushed.
    pub fn finish(mut self) -> Option<SessionPeaks> {
        let handle = self.writer_thread.take()?;
        let deadline = Instant::now() + RELEASE_TIMEOUT;
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        self.stop_signal.store(true, Ordering::Relaxed);
        handle.join().ok()
    }
}

impl Drop for DiskWriter {
    fn drop(&mut self) {
        self.stop_signal.store(true, Ordering::Relaxed);
        if let Some(handle) = self.writer_thread.take() {
            let _ = handle.join();
        }
    }
}

fn write_to_disk(
    mut consumer: rtrb::Consumer<f32>,
    sample_rate: SampleRate,
    total_channel_count: u16,
    outputs: Vec<ChannelOutput>,
    stop_signal: Arc<AtomicBool>,
    durable: Durable,
) -> SessionPeaks {
    let total = total_channel_count as usize;
    let spec = WavSpec {
        channels: 1,
        sample_rate: sample_rate.0,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };

    debug_assert!(
        outputs.iter().all(|o| (o.channel as usize) < total),
        "ChannelOutput.channel must be < total_channel_count"
    );

    let mut writers = open_writers(&outputs, spec);
    let mut peak_maps: Vec<PeakMapBuilder> = outputs
        .iter()
        .map(|_| PeakMapBuilder::new(sample_rate))
        .collect();
    let mut frame = vec![0.0f32; total];
    let mut filled = 0;
    let mut samples_written: u64 = 0;
    let mut last_flush = Instant::now();

    loop {
        // Read before draining, so nothing pushed before the producer
        // let go is left behind.
        let last_pass = consumer.is_abandoned() || stop_signal.load(Ordering::Relaxed);
        while let Ok(sample) = consumer.pop() {
            frame[filled] = sample;
            filled += 1;
            if filled == frame.len() {
                for ((writer, output), peak_map) in
                    writers.iter_mut().zip(outputs.iter()).zip(&mut peak_maps)
                {
                    let sample = frame[output.channel as usize];
                    writer.write_sample(sample).expect("Failed to write sample");
                    peak_map.push(sample);
                }
                samples_written += 1;
                filled = 0;
            }
        }

        if last_flush.elapsed() >= FLUSH_INTERVAL {
            flush_and_publish(&mut writers, samples_written, &durable);
            last_flush = Instant::now();
        }

        if last_pass {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    flush_and_publish(&mut writers, samples_written, &durable);
    finalize_writers(writers);
    let indexes = outputs.iter().map(|o| o.channel);
    let maps = peak_maps.into_iter().map(PeakMapBuilder::finish);
    SessionPeaks::from_tracks(indexes.zip(maps).collect())
}

fn flush_and_publish(
    writers: &mut [WavWriter<BufWriter<File>>],
    samples_written: u64,
    durable: &Durable,
) {
    for w in writers {
        w.flush().expect("Failed to flush WAV writer");
    }
    durable.publish(samples_written);
}

fn open_writers(outputs: &[ChannelOutput], spec: WavSpec) -> Vec<WavWriter<BufWriter<File>>> {
    outputs
        .iter()
        .map(|o| WavWriter::create(&o.path, spec).expect("Failed to create WAV file"))
        .collect()
}

fn finalize_writers(writers: Vec<WavWriter<BufWriter<File>>>) {
    for writer in writers {
        writer.finalize().expect("Failed to finalize WAV file");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::WavReader;
    use tempfile::tempdir;

    fn read_wav_samples(path: &std::path::Path) -> Vec<f32> {
        let mut reader = WavReader::open(path).expect("open wav");
        reader
            .samples::<f32>()
            .map(|s| s.expect("read sample"))
            .collect()
    }

    fn drain_wait() {
        // The writer loop sleeps 10ms between drains. Two cycles is enough
        // for any pushed samples to be picked up before we drop and join.
        std::thread::sleep(Duration::from_millis(30));
    }

    fn output(channel: u16, path: PathBuf) -> ChannelOutput {
        ChannelOutput { channel, path }
    }

    #[test]
    fn finish_returns_a_peak_map_of_the_routed_channels() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(1024);

        let outputs = vec![
            output(0, dir.path().join("ch0.wav")),
            output(1, dir.path().join("ch1.wav")),
        ];
        // 10 samples per peak-map bucket.
        let writer = DiskWriter::start(consumer, SampleRate(100), 3, outputs);

        // Channel 2 is loudest but not routed, so it mustn't show up.
        // Channel 1 goes negative in the second bucket.
        for i in 0..15 {
            let ch1 = if i < 10 { 0.1 } else { -0.6 };
            for s in [0.3, ch1, 0.9] {
                producer.push(s).unwrap();
            }
        }
        drop(producer);
        let peaks = writer.finish().expect("writer thread ran");

        assert_eq!(peaks.track(0).unwrap().peaks(), &[0.3, 0.3]);
        assert_eq!(peaks.track(1).unwrap().peaks(), &[0.1, 0.6]);
        assert!(peaks.track(2).is_none());
    }

    #[test]
    fn writes_only_routed_channels_demuxed_to_separate_wavs() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(1024);

        let outputs = vec![
            output(0, dir.path().join("ch0.wav")),
            output(2, dir.path().join("ch2.wav")),
        ];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 4, outputs);

        // 3 frames of 4 interleaved channels. Channel 0 carries 1/2/3,
        // channel 2 carries 10/20/30. Channels 1 and 3 aren't routed
        // and should be dropped.
        for &s in &[
            1.0, 99.0, 10.0, 99.0, 2.0, 99.0, 20.0, 99.0, 3.0, 99.0, 30.0, 99.0,
        ] {
            producer.push(s).unwrap();
        }

        drain_wait();
        drop(writer);

        let ch0 = read_wav_samples(&dir.path().join("ch0.wav"));
        let ch2 = read_wav_samples(&dir.path().join("ch2.wav"));
        assert_eq!(ch0, vec![1.0, 2.0, 3.0]);
        assert_eq!(ch2, vec![10.0, 20.0, 30.0]);
    }

    #[test]
    fn drop_finalizes_partial_frames_cleanly() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(1024);

        let outputs = vec![output(0, dir.path().join("ch0.wav"))];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 2, outputs);

        // Two complete frames, then one partial (only ch0).
        // The partial should not be written since it never completes.
        for &s in &[1.0, 0.0, 2.0, 0.0, 3.0] {
            producer.push(s).unwrap();
        }
        drain_wait();
        drop(writer);

        let ch0 = read_wav_samples(&dir.path().join("ch0.wav"));
        assert_eq!(ch0, vec![1.0, 2.0]);
    }

    #[test]
    fn writes_partial_frame_into_subsequent_call() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(1024);

        let outputs = vec![output(1, dir.path().join("ch1.wav"))];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 2, outputs);

        // Push samples in unaligned chunks; the demux state is preserved
        // across pop() calls, so frames should still align correctly.
        producer.push(1.0).unwrap();
        producer.push(10.0).unwrap();
        drain_wait();
        producer.push(2.0).unwrap();
        producer.push(20.0).unwrap();
        drain_wait();
        drop(writer);

        let ch1 = read_wav_samples(&dir.path().join("ch1.wav"));
        assert_eq!(ch1, vec![10.0, 20.0]);
    }

    #[test]
    fn finish_writes_everything_pushed_before_the_producer_is_dropped() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(4096);
        let outputs = vec![output(0, dir.path().join("ch0.wav"))];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 1, outputs);

        for i in 0..4000 {
            producer.push(i as f32).unwrap();
        }
        drop(producer);
        writer.finish().expect("writer thread ran");

        assert_eq!(read_wav_samples(&dir.path().join("ch0.wav")).len(), 4000);
    }

    #[test]
    fn finish_gives_up_on_a_producer_that_never_lets_go() {
        let dir = tempdir().unwrap();
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
        let outputs = vec![output(0, dir.path().join("ch0.wav"))];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 1, outputs);

        producer.push(1.0).unwrap();
        let started = Instant::now();
        writer.finish().expect("writer thread ran");

        assert!(started.elapsed() < RELEASE_TIMEOUT * 2);
        assert_eq!(read_wav_samples(&dir.path().join("ch0.wav")), vec![1.0]);
    }

    #[test]
    fn durable_covers_everything_once_the_writer_dies() {
        let dir = tempdir().unwrap();
        let (_producer, consumer) = rtrb::RingBuffer::<f32>::new(64);
        let outputs = vec![output(0, dir.path().join("missing").join("ch0.wav"))];
        let writer = DiskWriter::start(consumer, SampleRate(48000), 1, outputs);
        let durable = writer.durable();

        assert!(writer.finish().is_none(), "writer can't create its file");
        assert!(durable.covers(u64::MAX));
    }
}
