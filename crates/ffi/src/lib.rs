//! The engine as Swift sees it. Every change goes through `dispatch`;
//! everything else reads.

use std::fmt;
use std::sync::{Arc, Mutex};

use bounce_core::app::{App, AppError};
use bounce_core::app_engine::AppEngine as CoreEngine;
use bounce_core::audio::DeviceInfo;
use bounce_core::availability::Unavailable;
use bounce_core::disk_space;
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::last_used::LastUsed;
use bounce_core::mode::TransportMode;
use bounce_core::paths::{expand_home_dir, tilde};
use bounce_core::peak_map::{PeakMap, ScanStatus};
use bounce_core::player::Seek as CoreSeek;
use bounce_core::session::{self, Session};
use bounce_core::settings::{self, Settings};
use bounce_core::template::Template;
use bounce_core::timeline::{
    BounceStatus, MergeDirection as CoreMergeDirection, SegmentId, Timeline,
};

use crate::live_clock::LiveClock;

mod live_clock;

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
    Bouncing,
    LastTrack,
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
            Unavailable::Bouncing => Refusal::Bouncing,
            Unavailable::LastTrack => Refusal::LastTrack,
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
    /// How far into the newest column the view ends, from 0 to 1: draw
    /// every column this much of a column to the left.
    pub phase: f32,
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
    pub id: String,
    /// Where it starts, in samples, to seek to.
    pub segment: u64,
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
    pub id: String,
    /// Where its segment starts, in samples.
    pub segment: u64,
    pub name: String,
    pub start_secs: u64,
    pub end_secs: u64,
    pub bounce: Bounce,
    /// Which take color it's drawn in, matching `WaveMarker::take_color`.
    pub color: u8,
}

#[derive(uniffi::Record)]
pub struct UnnamedSegment {
    /// Where it starts, in samples, which names it to `name_segment`.
    pub segment: u64,
    pub start_secs: u64,
    pub end_secs: u64,
    /// A name to start from, the same "Take N" that marking would give.
    pub suggested_name: String,
}

/// The segment `N` names: a take to rename, or a stretch to make one.
#[derive(uniffi::Record)]
pub struct NamingTarget {
    pub segment: u64,
    pub take_id: Option<String>,
    /// Its name, or one to start from.
    pub name: String,
}

/// A saved setup: which inputs to add, and every input's name.
#[derive(uniffi::Record)]
pub struct TemplateInfo {
    /// Which template this is, to start a session with: its file.
    pub key: String,
    pub name: String,
    /// The input it was made on.
    pub device_name: String,
    /// How many inputs it adds.
    pub channels: u32,
}

impl From<&Template> for TemplateInfo {
    fn from(template: &Template) -> Self {
        TemplateInfo {
            key: template.key(),
            name: template.name.clone(),
            device_name: template.device_name.clone(),
            channels: template.scene.armed().count() as u32,
        }
    }
}

/// A saved session that can be opened for review.
#[derive(uniffi::Record)]
pub struct PastSession {
    pub path: String,
    pub name: String,
    /// When it was started, in seconds since 1970, when known.
    pub started: Option<i64>,
    pub length_secs: u64,
    pub tracks: u32,
    pub takes: u32,
}

/// A finished recording open for listening back.
#[derive(uniffi::Record)]
pub struct Review {
    pub length_millis: u64,
    pub sample_rate: u32,
    /// Its tracks, in the order of `review_tracks`' lanes.
    pub tracks: Vec<Channel>,
    /// How much of the waveform has been read from the tracks, while
    /// it's still being read.
    pub building_percent: Option<u8>,
    /// A track couldn't be read for the waveform.
    pub waveform_failed: bool,
}

/// Every track of the recording, start to end, sized for one view.
#[derive(uniffi::Record)]
pub struct ReviewTracks {
    pub lanes: Vec<Lane>,
    pub markers: Vec<WaveMarker>,
    pub takes: Vec<TakeSpan>,
}

/// Where to move the playhead.
#[derive(uniffi::Enum)]
pub enum Seek {
    Start,
    End,
    PreviousMarker,
    NextMarker,
    /// Back or forward from where it is, in seconds.
    By {
        secs: i64,
    },
    Millis {
        millis: u64,
    },
    /// To a sample of the recording, such as where a take starts.
    Sample {
        sample: u64,
    },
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
    /// The template the open session started from or last saved as.
    pub template: Option<String>,
    pub recorded_secs: u64,
    pub channels: Vec<Channel>,
    pub takes: Vec<TakeRow>,
    /// Stretches between markers that aren't takes yet.
    pub unnamed: Vec<UnnamedSegment>,
    pub bounces_in_flight: u32,
    /// How far back the live waveform reaches, while there is one.
    pub waveform_window_secs: Option<u64>,
    /// The live input's rate, while there is one.
    pub sample_rate: Option<u32>,
    /// The recording, once it's finished.
    pub review: Option<Review>,
    /// In review, where the take or unnamed stretch the playhead is in
    /// starts, in samples.
    pub playhead_segment: Option<u64>,
}

/// Which neighbor a segment merges into.
#[derive(uniffi::Enum, Clone, Copy)]
pub enum MergeDirection {
    Above,
    Below,
}

impl From<MergeDirection> for CoreMergeDirection {
    fn from(direction: MergeDirection) -> Self {
        match direction {
            MergeDirection::Above => CoreMergeDirection::Above,
            MergeDirection::Below => CoreMergeDirection::Below,
        }
    }
}

/// What a merge would do, to ask before doing it. The merged take keeps
/// `kept`'s name, the neighbor's if it has one; `replaced` is a take
/// whose name and MP3 go. Neither named only removes the marker.
#[derive(uniffi::Record)]
pub struct MergePreview {
    pub kept: Option<String>,
    pub replaced: Option<String>,
    pub start_secs: u64,
    pub end_secs: u64,
    pub marker_secs: u64,
}

/// Where sessions, bounces and templates go, with the home folder
/// written as `~`.
#[derive(uniffi::Record)]
pub struct Folders {
    pub sessions: String,
    pub bounces: String,
    pub templates: String,
}

/// Room left on the disk holding `folder`, which may start with `~`.
#[uniffi::export]
pub fn free_bytes(folder: String) -> Option<u64> {
    disk_space::free_bytes(&expand_home_dir(&folder))
}

#[derive(uniffi::Object)]
pub struct AppEngine {
    engine: CoreEngine,
    live_clock: Mutex<LiveClock>,
}

#[uniffi::export]
impl AppEngine {
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, EngineError> {
        let settings = Settings::load_or_create()?;
        let last_used = LastUsed::load(&settings::state_path());
        let engine = CoreEngine::start(App::new(settings, last_used));
        Ok(Arc::new(AppEngine {
            engine,
            live_clock: Mutex::default(),
        }))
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

    /// Starts a session on `input`, set up as the template `template`
    /// names, or with nothing added.
    pub fn start_session(
        &self,
        input: String,
        template: Option<String>,
    ) -> Result<(), EngineError> {
        let device = DeviceInfo::list()
            .into_iter()
            .find(|d| d.name() == input)
            .ok_or_else(|| EngineError::InputUnavailable {
                message: "it isn't connected".into(),
            })?;
        let template = match template {
            Some(key) => Some(
                self.find_template(&key)
                    .ok_or_else(|| EngineError::Failed {
                        message: "That template is gone. Pick another.".into(),
                    })?,
            ),
            None => None,
        };
        self.send(Action::StartSession {
            input: device,
            template,
        })
    }

    /// The saved templates, by name.
    pub fn templates(&self) -> Vec<TemplateInfo> {
        self.engine
            .lock()
            .list_templates()
            .iter()
            .map(TemplateInfo::from)
            .collect()
    }

    /// The template the last session was started with, to offer first,
    /// if it's still there.
    pub fn last_template(&self) -> Option<String> {
        let app = self.engine.lock();
        let remembered = app.last_used().template.clone()?;
        app.list_templates()
            .iter()
            .find(|t| t.is(&remembered))
            .map(Template::key)
    }

    /// Saves the session's inputs as a template called `name`, in place
    /// of one already called that. Refused once recording starts.
    pub fn save_template(&self, name: String) -> Result<(), EngineError> {
        self.send(Action::SaveTemplate(name))
    }

    pub fn folders(&self) -> Folders {
        let app = self.engine.lock();
        let settings = app.settings();
        Folders {
            sessions: tilde(&settings.sessions_dir),
            bounces: tilde(&settings.bounces_dir),
            templates: tilde(&settings.templates_dir),
        }
    }

    /// Points new sessions, bounces and templates at these folders,
    /// creating them. What's already in the old ones stays there, and a
    /// session keeps bouncing to the folder it started with.
    pub fn set_folders(&self, folders: Folders) -> Result<(), EngineError> {
        self.send(Action::SetFolders {
            sessions: folders.sessions,
            bounces: folders.bounces,
            templates: folders.templates,
        })
    }

    /// The template the last session changed, by name, while it can
    /// still be updated.
    pub fn template_offer(&self) -> Option<String> {
        self.engine
            .lock()
            .pending_template_update()
            .map(|t| t.name.clone())
    }

    /// Saves the changes the last session made back into its template.
    pub fn update_template(&self) -> Result<(), EngineError> {
        self.send(Action::UpdateTemplate)
    }

    /// Saved sessions with a recording, newest first.
    pub fn recent_sessions(&self) -> Result<Vec<PastSession>, EngineError> {
        let settings = self.engine.lock().settings().clone();
        Ok(session::list(&settings)?
            .iter()
            .filter(|s| s.has_recording())
            .map(|s| PastSession {
                path: s.dir().to_string_lossy().into_owned(),
                name: s.name.clone(),
                started: s.created_at().map(|at| at.timestamp()),
                length_secs: s.timeline().secs_at(s.end_sample().unwrap_or(0)),
                tracks: s.tracks().len() as u32,
                takes: s.timeline().takes().len() as u32,
            })
            .collect())
    }

    /// Opens the session saved at `path` for review, in place of any
    /// open one. Refused while recording.
    pub fn open_session(&self, path: String) -> Result<(), EngineError> {
        self.send(Action::OpenSession(path.into()))
    }

    /// Pauses, or plays on from the playhead.
    pub fn toggle_playback(&self) -> Result<(), EngineError> {
        self.send(Action::TogglePlayback)
    }

    pub fn seek(&self, to: Seek) -> Result<(), EngineError> {
        let mut app = self.engine.lock();
        let rate = app.session().map_or(1, |s| u64::from(s.sample_rate().0));
        let seek = match to {
            Seek::Start => CoreSeek::Start,
            Seek::End => CoreSeek::End,
            Seek::PreviousMarker => CoreSeek::PreviousMarker,
            Seek::NextMarker => CoreSeek::NextMarker,
            Seek::By { secs } => CoreSeek::By(secs),
            Seek::Millis { millis } => CoreSeek::To(millis * rate / 1000),
            Seek::Sample { sample } => CoreSeek::To(sample),
        };
        dispatch(Action::Seek(seek), &mut app)?;
        Ok(())
    }

    pub fn toggle_armed(&self, channel: u16) -> Result<(), EngineError> {
        self.send(Action::ToggleArmed(channel))
    }

    /// Names an input, or with `None` goes back to its number.
    pub fn set_label(&self, channel: u16, label: Option<String>) -> Result<(), EngineError> {
        self.send(Action::SetLabel(channel, label))
    }

    /// Deletes a recorded track in review, moving its file to the
    /// Trash. Bounces already made keep it.
    pub fn remove_track(&self, channel: u16) -> Result<(), EngineError> {
        self.send(Action::RemoveTrack(channel))
    }

    /// Renames the open session, moving its folder, file and bounces
    /// to match. A name already taken gets a number.
    pub fn rename_session(&self, name: String) -> Result<(), EngineError> {
        self.send(Action::RenameSession(name))
    }

    /// Renames the session saved at `path`, as the recent list has it,
    /// whether it's open or not.
    pub fn rename_saved_session(&self, path: String, name: String) -> Result<(), EngineError> {
        self.send(Action::RenameSavedSession {
            dir: path.into(),
            name,
        })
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

    /// Drops a marker where recording is, or at the playhead in review.
    pub fn drop_marker(&self) -> Result<(), EngineError> {
        self.send(Action::DropMarker)
    }

    /// Takes back the last marker while recording, or removes the one at
    /// the playhead in review.
    pub fn delete_marker(&self) -> Result<(), EngineError> {
        self.send(Action::DeleteMarker)
    }

    /// Drops a marker where recording is, or at the playhead in review,
    /// and makes the segment it closes a take, named "Take 3" and so on
    /// until renamed, which starts its bounce.
    pub fn mark_take(&self) -> Result<(), EngineError> {
        let mut app = self.engine.lock();
        dispatch(Action::DropMarker, &mut app)?;
        let Some(session) = app.session() else {
            return Ok(());
        };
        let timeline = session.timeline();
        let Some(segment) = marked_segment(&app).and_then(|i| timeline.segment_id(i)) else {
            return Ok(());
        };
        let name = placeholder_name(timeline.takes().iter().map(|t| t.name.as_str()));
        dispatch(Action::CreateTake { segment, name }, &mut app)?;
        Ok(())
    }

    /// The segment `mark_take` just closed, to ask for its name.
    pub fn marked_target(&self) -> Option<NamingTarget> {
        let app = self.engine.lock();
        naming(app.session()?.timeline(), marked_segment(&app)?)
    }

    /// The segment you're on: under the playhead in review, or the last
    /// one marked while recording.
    pub fn naming_target(&self) -> Option<NamingTarget> {
        let app = self.engine.lock();
        let timeline = app.session()?.timeline();
        let index = match app.player() {
            Some(player) => timeline.segment_at(player.playhead()),
            None => timeline.last_segment(),
        }?;
        naming(timeline, index)
    }

    /// Makes the segment starting at `segment` a take, which starts its
    /// bounce.
    pub fn name_segment(&self, segment: u64, name: String) -> Result<(), EngineError> {
        let segment = SegmentId::starting_at(segment);
        self.send(Action::CreateTake { segment, name })
    }

    /// What merging the segment starting at `segment` into its neighbor
    /// would do, or nothing when there's no neighbor that way.
    pub fn merge_preview(&self, segment: u64, direction: MergeDirection) -> Option<MergePreview> {
        let app = self.engine.lock();
        let timeline = app.session()?.timeline();
        let plan = timeline.plan_merge(SegmentId::starting_at(segment), direction.into())?;
        Some(MergePreview {
            kept: plan.name_source().map(|take| take.name.clone()),
            replaced: plan.replaced().map(|take| take.name.clone()),
            start_secs: timeline.secs_at(plan.start_sample),
            end_secs: timeline.secs_at(plan.end_sample),
            marker_secs: timeline.secs_at(plan.boundary_sample),
        })
    }

    /// Merges by removing the marker between the two. The merged take
    /// bounces again; the MP3s it replaces are deleted.
    pub fn merge_segments(
        &self,
        segment: u64,
        direction: MergeDirection,
    ) -> Result<(), EngineError> {
        self.send(Action::MergeSegments {
            source: SegmentId::starting_at(segment),
            target: direction.into(),
        })
    }

    /// The open session's folder of bounces, once there's one on disk.
    /// Asks the disk only once the engine is let go, since a sleeping
    /// drive can take seconds to answer.
    pub fn bounces_folder(&self) -> Option<String> {
        let folder = self
            .engine
            .lock()
            .session()?
            .files()
            .bounces()
            .to_path_buf();
        folder
            .is_dir()
            .then(|| folder.to_string_lossy().into_owned())
    }

    /// A take's MP3, once it's bounced and still there.
    pub fn bounce_file(&self, id: String) -> Option<String> {
        let take_id = uuid::Uuid::parse_str(&id).ok()?;
        let path = {
            let app = self.engine.lock();
            let take = app.session()?.timeline().take(take_id)?;
            if take.bounce_status != BounceStatus::Done {
                return None;
            }
            take.bounce_path.clone()?
        };
        path.is_file().then(|| path.to_string_lossy().into_owned())
    }

    /// Bounces a take again in review, from the tracks as they are now;
    /// its new MP3 replaces the old one. A take still bouncing carries on.
    pub fn rebounce_take(&self, id: String) -> Result<(), EngineError> {
        let Ok(take_id) = uuid::Uuid::parse_str(&id) else {
            return Ok(());
        };
        self.send(Action::RebounceTake { take_id })
    }

    /// Bounces every take again in review, as `rebounce_take` does.
    pub fn rebounce_all(&self) -> Result<(), EngineError> {
        self.send(Action::RebounceAll)
    }

    /// Takes the name off a take and deletes its MP3. Its markers stay,
    /// so the stretch is there to name again.
    pub fn delete_take(&self, id: String) -> Result<(), EngineError> {
        let Ok(take_id) = uuid::Uuid::parse_str(&id) else {
            return Ok(());
        };
        self.send(Action::DeleteTake { take_id })
    }

    /// Renames the take, and its MP3 once bounced. A blank name or an
    /// unknown take changes nothing.
    pub fn rename_take(&self, id: String, name: String) -> Result<(), EngineError> {
        let Ok(take_id) = uuid::Uuid::parse_str(&id) else {
            return Ok(());
        };
        self.send(Action::RenameTake { take_id, name })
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
                        id: t.id.to_string(),
                        segment: t.start_sample,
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
            template: app.session().and_then(|s| s.template()).map(String::from),
            recorded_secs: app.recording_duration_millis().unwrap_or(0) / 1000,
            channels,
            takes,
            unnamed: app
                .session()
                .map(|s| unnamed(s.timeline()))
                .unwrap_or_default(),
            bounces_in_flight: app.bounces_in_flight() as u32,
            waveform_window_secs: app.recorder().map(|r| r.level_history.window_secs()),
            sample_rate: app.recorder().map(|r| r.input_device.sample_rate().0),
            review: review(&app),
            playhead_segment: playhead_segment(&app),
        }
    }

    /// How far into the recording, or in review where the playhead
    /// is, in milliseconds, for a clock that shows fractions of a
    /// second. Cheap enough to call every frame.
    pub fn clock_millis(&self) -> u64 {
        let app = self.engine.lock();
        match (app.player(), app.session()) {
            (Some(player), Some(session)) => millis(player.playhead(), session),
            _ => app.recording_duration_millis().unwrap_or(0),
        }
    }

    /// The live input's meters, in the same order as the snapshot's
    /// channels. Cheap enough to call every frame.
    pub fn meters(&self) -> Vec<Meter> {
        let app = self.engine.lock();
        if let Some(player) = app.player() {
            let levels = player.meters.display_levels();
            let holds = player.meters.peak_holds();
            return levels
                .iter()
                .zip(holds)
                .map(|(&level, &peak_hold)| Meter { level, peak_hold })
                .collect();
        }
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

    /// Every input's waveform `columns` wide, for the frame shown at
    /// `frame_secs` on any steady clock, or nothing outside a live
    /// session. Cheap enough to call every frame.
    pub fn live_tracks(&self, columns: u32, frame_secs: f64) -> Option<LiveTracks> {
        let app = self.engine.lock();
        let input = &app.recorder()?.input_device;
        let now = self
            .live_clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .at(input.sample_position(), input.sample_rate().0, frame_secs);
        let tracks = app.live_tracks(columns as usize, now)?;
        let takes = app.session().map_or(&[][..], |s| s.timeline().takes());
        Some(LiveTracks {
            window_secs: tracks.window_secs,
            phase: tracks.phase,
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
                        id: take.id.to_string(),
                        segment: take.start_sample,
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

    /// Every track of the finished recording from `start_millis` to
    /// `end_millis`, `columns` wide, or nothing outside review.
    pub fn review_tracks(
        &self,
        columns: u32,
        start_millis: u64,
        end_millis: u64,
    ) -> Option<ReviewTracks> {
        let app = self.engine.lock();
        let peaks = app.player()?.peaks.peaks();
        let session = app.session()?;
        let timeline = session.timeline();
        let rate = u64::from(session.sample_rate().0);
        let length = session.end_sample().unwrap_or(0);
        let start = (start_millis * rate / 1000).min(length);
        let layout = ReviewLayout {
            start,
            end: (end_millis * rate / 1000).clamp(start + 1, length.max(start + 1)),
            columns: u64::from(columns.max(1)),
        };
        let lanes = session
            .tracks()
            .iter()
            .map(|track| {
                let levels: Vec<f32> = (0..layout.columns)
                    .map(|c| {
                        peaks
                            .track(track.index)
                            .and_then(|map| level_over(map, layout.samples(c)))
                            .unwrap_or(-1.0)
                    })
                    .collect();
                Lane {
                    recorded: levels.iter().map(|&l| l >= 0.0).collect(),
                    levels,
                }
            })
            .collect();
        Some(ReviewTracks {
            lanes,
            markers: timeline
                .markers()
                .iter()
                .filter(|m| layout.shows(m.sample))
                .map(|m| WaveMarker {
                    column: layout.column(m.sample),
                    take_color: timeline.marker_color_index(m.sample),
                })
                .collect(),
            takes: review_takes(timeline, &layout),
        })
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

    fn find_template(&self, key: &str) -> Option<Template> {
        self.engine
            .lock()
            .list_templates()
            .into_iter()
            .find(|t| t.key() == key)
    }
}

/// The segment a marker just closed: the last one while recording, or
/// in review the one ending on the marker at or behind the playhead,
/// as the TUI's T has it.
fn marked_segment(app: &App) -> Option<usize> {
    let timeline = app.session()?.timeline();
    let Some(player) = app.player() else {
        return timeline.last_segment();
    };
    let marker = timeline
        .markers()
        .iter()
        .map(|m| m.sample)
        .filter(|&m| m <= player.playhead())
        .max()?;
    timeline.segment_ending_at(marker)
}

fn naming(timeline: &Timeline, index: usize) -> Option<NamingTarget> {
    let (start, _) = timeline.segments().nth(index)?;
    let take = timeline.takes().iter().find(|t| t.start_sample == start);
    Some(NamingTarget {
        segment: start,
        take_id: take.map(|t| t.id.to_string()),
        name: take.map_or_else(
            || placeholder_name(timeline.takes().iter().map(|t| t.name.as_str())),
            |t| t.name.clone(),
        ),
    })
}

fn unnamed(timeline: &Timeline) -> Vec<UnnamedSegment> {
    let suggested_name = placeholder_name(timeline.takes().iter().map(|t| t.name.as_str()));
    timeline
        .segments()
        .filter(|&(start, _)| !timeline.takes().iter().any(|t| t.start_sample == start))
        .map(|(start, end)| UnnamedSegment {
            segment: start,
            start_secs: timeline.secs_at(start),
            end_secs: timeline.secs_at(end),
            suggested_name: suggested_name.clone(),
        })
        .collect()
}

/// The first "Take N" not already in use, counting on from the takes
/// there are.
fn placeholder_name<'a>(names: impl Iterator<Item = &'a str> + Clone) -> String {
    let count = names.clone().count();
    (count + 1..)
        .map(|n| format!("Take {n}"))
        .find(|name| !names.clone().any(|used| used == name))
        .expect("unbounded")
}

fn review(app: &App) -> Option<Review> {
    let player = app.player()?;
    let session = app.session()?;
    let peaks = &player.peaks;
    let length = player.length().max(1);
    Some(Review {
        length_millis: millis(player.length(), session),
        sample_rate: session.sample_rate().0,
        tracks: session
            .tracks()
            .iter()
            .map(|t| Channel {
                index: t.index,
                number: t.number(),
                label: t.label.clone(),
                armed: false,
            })
            .collect(),
        building_percent: (peaks.status() == ScanStatus::Scanning)
            .then(|| (peaks.peaks().covered_samples() * 100 / length).min(99) as u8),
        waveform_failed: peaks.status() == ScanStatus::Failed,
    })
}

fn millis(sample: u64, session: &Session) -> u64 {
    sample * 1000 / u64::from(session.sample_rate().0).max(1)
}

/// The stretch of the recording in view, spread across `columns`.
struct ReviewLayout {
    start: u64,
    end: u64,
    columns: u64,
}

impl ReviewLayout {
    fn span(&self) -> u64 {
        self.end - self.start
    }

    fn samples(&self, column: u64) -> std::ops::Range<u64> {
        let from = self.start + column * self.span() / self.columns;
        let to = self.start + ((column + 1) * self.span()).div_ceil(self.columns);
        from..to
    }

    fn shows(&self, sample: u64) -> bool {
        (self.start..=self.end).contains(&sample)
    }

    fn column(&self, sample: u64) -> u32 {
        let offset = sample.clamp(self.start, self.end) - self.start;
        (offset * self.columns / self.span()).min(self.columns - 1) as u32
    }
}

/// The loudest peak across `samples`, or, when they're narrower than
/// the map's buckets, a blend of the two nearest so a close zoom curves
/// instead of stepping.
fn level_over(map: &PeakMap, samples: std::ops::Range<u64>) -> Option<f32> {
    let bucket = u64::from(map.bucket_samples());
    if samples.end - samples.start >= bucket {
        return map.peak_between(samples);
    }
    let peaks = map.peaks();
    let middle = (samples.start + samples.end) / 2;
    if middle / bucket >= peaks.len() as u64 {
        return None;
    }
    let at = (middle as f64 / bucket as f64 - 0.5).max(0.0);
    let i = at as usize;
    let next = peaks.get(i + 1).unwrap_or(&peaks[i]);
    Some(peaks[i] + (next - peaks[i]) * (at - i as f64) as f32)
}

fn playhead_segment(app: &App) -> Option<u64> {
    let timeline = app.session()?.timeline();
    let at = timeline.segment_at(app.player()?.playhead())?;
    timeline.segments().nth(at).map(|(start, _)| start)
}

fn review_takes(timeline: &Timeline, layout: &ReviewLayout) -> Vec<TakeSpan> {
    timeline
        .takes()
        .iter()
        .filter(|t| t.end_sample > layout.start && t.start_sample < layout.end)
        .map(|t| TakeSpan {
            id: t.id.to_string(),
            segment: t.start_sample,
            start_column: layout.column(t.start_sample),
            end_column: layout.column(t.end_sample),
            name: t.name.clone(),
            color: t.color_index,
            bounce: t.bounce_status.into(),
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_counts_on_from_the_takes() {
        assert_eq!(placeholder_name([].into_iter()), "Take 1");
        assert_eq!(placeholder_name(["Verse", "Chorus"].into_iter()), "Take 3");
    }

    #[test]
    fn placeholder_skips_a_name_in_use() {
        assert_eq!(placeholder_name(["Take 3", "Bridge"].into_iter()), "Take 4");
        assert_eq!(placeholder_name(["Take 3", "Take 4"].into_iter()), "Take 5");
    }
}
