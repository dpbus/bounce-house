use chrono::{DateTime, Local};

use crate::audio::{DeviceFault, DeviceInfo, InputDevice, InputError, LevelObservation};
use crate::capture::{Capture, Recorded};
use crate::level_history::LevelHistory;
use crate::meters::Meters;
use crate::scene::Scene;
use crate::template::Template;

/// The live gear: the open input, its meters and recent waveform, the
/// scene being recorded, and the capture once tape is rolling.
pub struct Recorder {
    pub input_device: InputDevice,
    levels_consumer: rtrb::Consumer<LevelObservation>,
    pub scene: Scene,
    pub meters: Meters,
    pub level_history: LevelHistory,
    capture: Option<Capture>,
    since: DateTime<Local>,
}

impl Recorder {
    /// Opens the input, armed and labeled as `scene` was where this
    /// interface has the same inputs.
    pub fn start(info: &DeviceInfo, scene: &Scene) -> Result<Self, InputError> {
        let (input_device, levels_consumer) = InputDevice::start(info)?;
        let n = input_device.channel_count() as usize;
        let mut fresh = Scene::blank(input_device.channel_count());
        fresh.apply(scene);
        Ok(Recorder {
            input_device,
            levels_consumer,
            scene: fresh,
            meters: Meters::new(n),
            level_history: LevelHistory::new(n),
            capture: None,
            since: Local::now(),
        })
    }

    /// Seconds since this recorder was set up, for the live clock.
    pub fn live_secs(&self) -> u64 {
        (Local::now() - self.since).num_seconds().max(0) as u64
    }

    pub fn capture(&self) -> Option<&Capture> {
        self.capture.as_ref()
    }

    pub fn capture_mut(&mut self) -> Option<&mut Capture> {
        self.capture.as_mut()
    }

    pub fn roll(&mut self, capture: Capture) {
        debug_assert!(self.capture.is_none());
        self.capture = Some(capture);
    }

    /// Ends the recording. The input stays open until the recorder is
    /// dropped.
    pub fn stop(&mut self) -> Option<Recorded> {
        self.capture.take().map(Capture::stop)
    }

    pub fn drain_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        self.input_device.faults().drain()
    }

    pub fn tick(&mut self) {
        while let Ok(obs) = self.levels_consumer.pop() {
            let recorded = self.capture.as_ref().is_some_and(|c| c.records(obs.sample));
            self.meters.observe(&obs);
            self.level_history
                .push(obs.sample, recorded, &obs.channel_peaks);
        }
        self.meters.decay();
        self.level_history.evict_old(
            self.input_device.sample_position(),
            self.input_device.sample_rate().0 as u64,
        );
    }

    pub fn snapshot_template(&self, name: &str) -> Template {
        Template {
            name: name.to_string(),
            device_name: self.input_device.name().to_string(),
            scene: self.scene.clone(),
            file: None,
        }
    }
}
