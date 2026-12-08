pub const MAX_CHANNELS: usize = 128;

#[derive(Clone, Copy)]
pub struct LevelObservation {
    pub sample: u64,
    pub channel_peaks: [f32; MAX_CHANNELS],
}

#[cfg(test)]
impl LevelObservation {
    pub(crate) fn fixture(sample: u64, peaks: &[f32]) -> Self {
        let mut channel_peaks = [0.0; MAX_CHANNELS];
        channel_peaks[..peaks.len()].copy_from_slice(peaks);
        LevelObservation {
            sample,
            channel_peaks,
        }
    }
}
