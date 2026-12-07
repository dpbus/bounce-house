use crate::audio::{DeviceFault, DeviceInfo, InputDevice, LevelObservation, OutputDevice};
use crate::channel::Channel;
use crate::level_history::LevelHistory;
use crate::meters::Meters;
use crate::scene::Scene;
use crate::template::Template;

pub struct Mixer {
    pub input_device: InputDevice,
    /// `None` for input-only devices (debug fakes).
    pub output_device: Option<OutputDevice>,
    pub levels_consumer: rtrb::Consumer<LevelObservation>,
    pub scene: Scene,
    pub meters: Meters,
    pub level_history: LevelHistory,
}

impl Mixer {
    pub fn start(info: &DeviceInfo) -> Self {
        let (input_device, levels_consumer) = InputDevice::start(info);
        let output_device = OutputDevice::start();
        let n = input_device.channel_count() as usize;
        let scene = Scene::blank(input_device.channel_count());
        Mixer {
            input_device,
            output_device,
            levels_consumer,
            scene,
            meters: Meters::new(n),
            level_history: LevelHistory::new(),
        }
    }

    pub fn drain_faults(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        let output = self.output_device.iter().flat_map(|d| d.faults().drain());
        self.input_device.faults().drain().chain(output)
    }

    pub fn cycle_waveform_window(&mut self) {
        self.level_history.cycle_window();
    }

    pub fn drain_observations(&mut self, recorded: bool) {
        while let Ok(obs) = self.levels_consumer.pop() {
            self.meters.observe(&obs);
            let combined = combined_armed_peak(&obs.channel_peaks, self.scene.channels());
            self.level_history.push(obs.sample, combined, recorded);
        }
        self.meters.decay();
    }

    pub fn evict_old_history(&mut self) {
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
        }
    }
}

fn combined_armed_peak(peaks: &[f32], channels: &[Channel]) -> f32 {
    channels
        .iter()
        .zip(peaks)
        .filter(|(c, _)| c.armed)
        .map(|(_, &p)| p)
        .fold(0.0_f32, f32::max)
}
