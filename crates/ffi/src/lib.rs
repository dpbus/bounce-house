//! The engine as Swift sees it. Every change goes through `dispatch`;
//! everything else reads.

use std::fmt;
use std::sync::Arc;

use bounce_core::app::{App, AppError};
use bounce_core::app_engine::AppEngine as CoreEngine;
use bounce_core::audio::DeviceInfo;
use bounce_core::availability::Unavailable;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::last_used::LastUsed;
use bounce_core::level_history::WAVEFORM_WINDOWS_SECS;
use bounce_core::mode::TransportMode;
use bounce_core::settings::{self, Settings};
use bounce_core::timeline::BounceStatus;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum EngineError {
    /// Not possible right now. Clients word `reason` their own way.
    Refused {
        reason: Refusal,
    },
    /// The input couldn't be opened; `message` says why, as "it ...".
    InputUnavailable {
        message: String,
    },
    SessionUnreadable {
        message: String,
    },
    Failed {
        message: String,
    },
}

/// Why something can't happen right now.
#[derive(Debug, uniffi::Enum)]
pub enum Refusal {
    NotWhileRecording,
    NotWhilePlaying,
    NotRecording,
    Paused,
    NotPaused,
    AlreadyRecorded,
    NothingArmed,
    NoSegments,
    NoMarkerToRemove,
    NotOnMarker,
    InsideTake,
    TakeBoundary,
    NothingRecorded,
    NoOutputDevice,
    OutputRateUnsupported { rate: u32 },
    NoSession,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Refused { reason } => write!(f, "{reason:?}"),
            EngineError::InputUnavailable { message }
            | EngineError::SessionUnreadable { message }
            | EngineError::Failed { message } => f.write_str(message),
        }
    }
}

impl From<AppError> for EngineError {
    fn from(err: AppError) -> Self {
        match err {
            AppError::Unavailable(why) => EngineError::Refused { reason: why.into() },
            AppError::InputUnavailable(err) => EngineError::InputUnavailable {
                message: err.to_string(),
            },
            AppError::SessionUnreadable(err) => EngineError::SessionUnreadable {
                message: err.to_string(),
            },
            AppError::Io(err) => err.into(),
        }
    }
}

impl From<std::io::Error> for EngineError {
    fn from(err: std::io::Error) -> Self {
        EngineError::Failed {
            message: err.to_string(),
        }
    }
}

impl From<Unavailable> for Refusal {
    fn from(why: Unavailable) -> Self {
        match why {
            Unavailable::NotWhileRecording => Refusal::NotWhileRecording,
            Unavailable::NotWhilePlaying => Refusal::NotWhilePlaying,
            Unavailable::NotRecording => Refusal::NotRecording,
            Unavailable::Paused => Refusal::Paused,
            Unavailable::NotPaused => Refusal::NotPaused,
            Unavailable::AlreadyRecorded => Refusal::AlreadyRecorded,
            Unavailable::NothingArmed => Refusal::NothingArmed,
            Unavailable::NoSegments => Refusal::NoSegments,
            Unavailable::NoMarkerToRemove => Refusal::NoMarkerToRemove,
            Unavailable::NotOnMarker => Refusal::NotOnMarker,
            Unavailable::InsideTake => Refusal::InsideTake,
            Unavailable::TakeBoundary => Refusal::TakeBoundary,
            Unavailable::NothingRecorded => Refusal::NothingRecorded,
            Unavailable::NoOutputDevice => Refusal::NoOutputDevice,
            Unavailable::OutputRateUnsupported { rate } => Refusal::OutputRateUnsupported { rate },
            Unavailable::NoSession => Refusal::NoSession,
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
pub struct Channel {
    pub index: u16,
    /// As people read it, counting from 1.
    pub number: u16,
    pub label: Option<String>,
    pub armed: bool,
}

/// One channel's meter. Linear, 0.0 to 1.0 and beyond for overs.
#[derive(uniffi::Record)]
pub struct Meter {
    pub level: f32,
    pub peak_hold: f32,
}

/// Every input's recent history, scrolling, sized for one view.
#[derive(uniffi::Record)]
pub struct LiveTracks {
    pub window_secs: u64,
    /// One lane per channel, in the snapshot's order.
    pub lanes: Vec<Lane>,
    pub markers: Vec<WaveMarker>,
    pub takes: Vec<TakeSpan>,
}

/// One input's waveform, left to right.
#[derive(uniffi::Record)]
pub struct Lane {
    /// Linear peaks, as a `Meter`'s level; negative where there's no
    /// audio yet.
    pub levels: Vec<f32>,
    /// Whether each column was recorded.
    pub recorded: Vec<bool>,
}

#[derive(uniffi::Record)]
pub struct WaveMarker {
    pub column: u32,
    /// The color of the take it bounds, as `TakeRow::color`.
    pub take_color: Option<u8>,
}

/// The columns a take covers, clipped to the view.
#[derive(uniffi::Record)]
pub struct TakeSpan {
    pub start_column: u32,
    pub end_column: u32,
    pub name: String,
    pub color: u8,
    pub bounce: Bounce,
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
    /// Which take color it's drawn in, matching `WaveMarker::take_color`.
    pub color: u8,
}

/// The state that changes now and then, for views to observe. Levels
/// change every frame and come from `meters` instead.
#[derive(uniffi::Record)]
pub struct Snapshot {
    /// The open session's name; none on the home screen.
    pub session: Option<String>,
    pub transport: Transport,
    /// The live device's name while setting up or recording.
    pub input: Option<String>,
    pub recorded_secs: u64,
    pub channels: Vec<Channel>,
    pub takes: Vec<TakeRow>,
    pub bounces_in_flight: u32,
    /// How far back the live waveform reaches, while there is one.
    pub waveform_window_secs: Option<u64>,
    /// The live input's rate, while there is one.
    pub sample_rate: Option<u32>,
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

    /// The input the last session was started with, to offer first.
    pub fn last_input(&self) -> Option<String> {
        self.engine.lock().last_used().input.clone()
    }

    /// Closes the session, back to choosing an input. Refused while
    /// recording.
    pub fn go_home(&self) -> Result<(), EngineError> {
        self.send(Action::GoHome)
    }

    pub fn start_session(&self, input: String) -> Result<(), EngineError> {
        let device = DeviceInfo::list()
            .into_iter()
            .find(|d| d.name() == input)
            .ok_or_else(|| EngineError::InputUnavailable {
                message: "it isn't connected".into(),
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

    pub fn pause(&self) -> Result<(), EngineError> {
        self.send(Action::Pause)
    }

    pub fn resume(&self) -> Result<(), EngineError> {
        self.send(Action::Resume)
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
                r.scene
                    .channels()
                    .iter()
                    .map(|c| Channel {
                        index: c.index,
                        number: c.number(),
                        label: c.label.clone(),
                        armed: c.armed,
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
                        color: t.color_index,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Snapshot {
            session: app.session().map(|s| s.name.clone()),
            transport: app.transport().into(),
            input: app.recorder().map(|r| r.input_device.name().to_string()),
            recorded_secs: app.recording_duration_millis().unwrap_or(0) / 1000,
            channels,
            takes,
            bounces_in_flight: app.bounces_in_flight() as u32,
            waveform_window_secs: app.recorder().map(|r| r.level_history.window_secs()),
            sample_rate: app.recorder().map(|r| r.input_device.sample_rate().0),
        }
    }

    /// How far into the recording, in milliseconds, for a clock that
    /// shows fractions of a second. Cheap enough to call every frame.
    pub fn clock_millis(&self) -> u64 {
        self.engine.lock().recording_duration_millis().unwrap_or(0)
    }

    /// The live input's meters, in the same order as the snapshot's
    /// channels. Cheap enough to call every frame.
    pub fn meters(&self) -> Vec<Meter> {
        let app = self.engine.lock();
        let Some(recorder) = app.recorder() else {
            return Vec::new();
        };
        let levels = recorder.meters.display_levels();
        let holds = recorder.meters.peak_holds();
        recorder
            .scene
            .channels()
            .iter()
            .map(|c| {
                let i = c.index as usize;
                Meter {
                    level: levels.get(i).copied().unwrap_or(0.0),
                    peak_hold: holds.get(i).copied().unwrap_or(0.0),
                }
            })
            .collect()
    }

    /// Every input's waveform `columns` wide, or nothing outside a live
    /// session. Cheap enough to call every frame.
    pub fn live_tracks(&self, columns: u32) -> Option<LiveTracks> {
        let app = self.engine.lock();
        let tracks = app.live_tracks(columns as usize)?;
        let takes = app.session().map_or(&[][..], |s| s.timeline().takes());
        Some(LiveTracks {
            window_secs: tracks.window_secs,
            lanes: tracks
                .channels
                .into_iter()
                .map(|amps| Lane {
                    levels: amps
                        .iter()
                        .map(|a| a.map_or(-1.0, |(level, _)| level))
                        .collect(),
                    recorded: amps.iter().map(|a| a.is_some_and(|(_, r)| r)).collect(),
                })
                .collect(),
            markers: tracks
                .markers
                .into_iter()
                .map(|m| WaveMarker {
                    column: m.col as u32,
                    take_color: m.color,
                })
                .collect(),
            takes: tracks
                .takes
                .into_iter()
                .filter_map(|span| {
                    let take = takes.iter().find(|t| t.id == span.take)?;
                    Some(TakeSpan {
                        start_column: span.start_col as u32,
                        end_column: span.end_col as u32,
                        name: take.name.clone(),
                        color: take.color_index,
                        bounce: take.bounce_status.into(),
                    })
                })
                .collect(),
        })
    }

    /// The lengths the live waveform can show, shortest first.
    pub fn waveform_windows(&self) -> Vec<u64> {
        WAVEFORM_WINDOWS_SECS.to_vec()
    }

    pub fn set_waveform_window(&self, secs: u64) -> Result<(), EngineError> {
        self.send(Action::SetWaveformWindow { secs })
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
