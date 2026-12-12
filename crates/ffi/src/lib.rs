//! The engine as Swift sees it. Every change goes through `dispatch`;
//! everything else reads.

use std::fmt;
use std::sync::Arc;

use bounce_core::app::{App, AppError};
use bounce_core::app_engine::AppEngine as CoreEngine;
use bounce_core::audio::DeviceInfo;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::last_used::LastUsed;
use bounce_core::mode::TransportMode;
use bounce_core::settings::{self, Settings};
use bounce_core::timeline::BounceStatus;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum EngineError {
    /// Not possible right now, or it failed; `message` says why.
    Refused { message: String },
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Refused { message } => f.write_str(message),
        }
    }
}

impl From<AppError> for EngineError {
    fn from(err: AppError) -> Self {
        EngineError::Refused {
            message: err.to_string(),
        }
    }
}

impl From<std::io::Error> for EngineError {
    fn from(err: std::io::Error) -> Self {
        EngineError::Refused {
            message: err.to_string(),
        }
    }
}

#[derive(uniffi::Record)]
pub struct Input {
    pub name: String,
    pub channels: u16,
    pub sample_rate: u32,
}

#[derive(uniffi::Enum)]
pub enum Transport {
    Idle,
    Recording,
    Paused,
    Playing,
}

#[derive(uniffi::Record)]
pub struct ChannelStrip {
    pub index: u16,
    pub label: Option<String>,
    pub armed: bool,
    /// Linear, 0.0 to 1.0 and beyond for overs.
    pub level: f32,
    pub peak_hold: f32,
}

#[derive(uniffi::Enum)]
pub enum Bounce {
    Pending,
    Bouncing,
    Done,
    Failed,
}

#[derive(uniffi::Record)]
pub struct TakeRow {
    pub name: String,
    pub start_secs: u64,
    pub end_secs: u64,
    pub bounce: Bounce,
}

/// Everything a frame draws, copied out under one short lock.
#[derive(uniffi::Record)]
pub struct Snapshot {
    pub transport: Transport,
    /// The live device's name while setting up or recording.
    pub input: Option<String>,
    pub recorded_secs: u64,
    pub channels: Vec<ChannelStrip>,
    pub takes: Vec<TakeRow>,
    pub bounces_in_flight: u32,
}

#[derive(uniffi::Object)]
pub struct AppEngine {
    engine: CoreEngine,
}

#[uniffi::export]
impl AppEngine {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, EngineError> {
        let settings = Settings::load_or_create()?;
        let last_used = LastUsed::load(&settings::state_path());
        let engine = CoreEngine::start(App::new(settings, last_used));
        Ok(Arc::new(AppEngine { engine }))
    }

    pub fn inputs(&self) -> Vec<Input> {
        DeviceInfo::list()
            .iter()
            .map(|d| Input {
                name: d.name().to_string(),
                channels: d.input_channel_count(),
                sample_rate: d.input_sample_rate().0,
            })
            .collect()
    }

    pub fn start_session(&self, input: String) -> Result<(), EngineError> {
        let device = DeviceInfo::list()
            .into_iter()
            .find(|d| d.name() == input)
            .ok_or_else(|| EngineError::Refused {
                message: format!("{input} isn't connected"),
            })?;
        self.send(Action::StartSession {
            input: device,
            template: None,
        })
    }

    pub fn toggle_armed(&self, channel: u16) -> Result<(), EngineError> {
        self.send(Action::ToggleArmed(channel))
    }

    pub fn start_recording(&self) -> Result<(), EngineError> {
        self.send(Action::StartRecording)
    }

    pub fn stop_recording(&self) -> Result<(), EngineError> {
        self.send(Action::StopRecording)
    }

    /// Drops a marker where recording is and names the segment it
    /// closes, which starts its bounce.
    pub fn mark_take(&self, name: String) -> Result<(), EngineError> {
        let mut app = self.engine.lock();
        dispatch(Action::DropMarker, &mut app)?;
        let segment = app.session().and_then(|s| {
            let timeline = s.timeline();
            timeline.last_segment().and_then(|i| timeline.segment_id(i))
        });
        if let Some(segment) = segment {
            dispatch(Action::CreateTake { segment, name }, &mut app)?;
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        let app = self.engine.lock();
        let channels = app
            .recorder()
            .map(|r| {
                let levels = r.meters.display_levels();
                let holds = r.meters.peak_holds();
                r.scene
                    .channels()
                    .iter()
                    .map(|c| {
                        let i = c.index as usize;
                        ChannelStrip {
                            index: c.index,
                            label: c.label.clone(),
                            armed: c.armed,
                            level: levels.get(i).copied().unwrap_or(0.0),
                            peak_hold: holds.get(i).copied().unwrap_or(0.0),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let takes = app
            .session()
            .map(|s| {
                let timeline = s.timeline();
                timeline
                    .takes()
                    .iter()
                    .map(|t| TakeRow {
                        name: t.name.clone(),
                        start_secs: timeline.secs_at(t.start_sample),
                        end_secs: timeline.secs_at(t.end_sample),
                        bounce: t.bounce_status.into(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Snapshot {
            transport: app.transport().into(),
            input: app.recorder().map(|r| r.input_device.name().to_string()),
            recorded_secs: app.recording_duration_secs().unwrap_or(0),
            channels,
            takes,
            bounces_in_flight: app.bounces_in_flight() as u32,
        }
    }

    /// Trouble the devices have reported since last asked, once each.
    pub fn take_faults(&self) -> Vec<String> {
        let app = self.engine.lock();
        app.drain_device_faults().map(|f| f.to_string()).collect()
    }
}

impl AppEngine {
    fn send(&self, action: Action) -> Result<(), EngineError> {
        dispatch(action, &mut self.engine.lock())?;
        Ok(())
    }
}

impl From<TransportMode> for Transport {
    fn from(mode: TransportMode) -> Self {
        match mode {
            TransportMode::Idle => Transport::Idle,
            TransportMode::Recording => Transport::Recording,
            TransportMode::Paused => Transport::Paused,
            TransportMode::Playing => Transport::Playing,
        }
    }
}

impl From<BounceStatus> for Bounce {
    fn from(status: BounceStatus) -> Self {
        match status {
            BounceStatus::Pending => Bounce::Pending,
            BounceStatus::Bouncing => Bounce::Bouncing,
            BounceStatus::Done => Bounce::Done,
            BounceStatus::Failed => Bounce::Failed,
        }
    }
}
