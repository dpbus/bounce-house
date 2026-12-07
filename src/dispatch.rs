use std::io;
use std::path::PathBuf;

use uuid::Uuid;

use crate::app::{App, AppError};
use crate::template::Template;
use crate::timeline::MergeDirection;

pub enum Action {
    StartRecording,
    StopRecording,
    TogglePause,
    TogglePlayback,
    PlaySegment {
        segment: usize,
    },
    StopPlayback,
    OpenSession(PathBuf),
    NewSession,
    DropMarker,
    DeleteLastMarker,
    CreateTake {
        segment: usize,
        name: String,
    },
    RenameTake {
        take_id: Uuid,
        name: String,
    },
    MergeSegments {
        source: usize,
        target: MergeDirection,
    },
    SaveTemplate(String),
    LoadTemplate(Template),
    ToggleArmed(u16),
    SetLabel(u16, Option<String>),
    CycleWaveformWindow,
}

#[derive(Debug)]
pub enum DispatchError {
    App(AppError),
    Io,
}

impl From<AppError> for DispatchError {
    fn from(err: AppError) -> Self {
        DispatchError::App(err)
    }
}

impl From<io::Error> for DispatchError {
    fn from(_: io::Error) -> Self {
        DispatchError::Io
    }
}

pub fn dispatch(action: Action, app: &mut App) -> Result<(), DispatchError> {
    match action {
        Action::StartRecording => app.start_recording()?,
        Action::StopRecording => app.stop_recording(),
        Action::TogglePause => app.toggle_pause(),
        Action::TogglePlayback => toggle_playback(app),
        Action::PlaySegment { segment } => app.play_segment(segment),
        Action::StopPlayback => app.transport.stop_playback(),
        Action::OpenSession(dir) => app.open_session(&dir)?,
        Action::NewSession => app.new_session()?,
        Action::DropMarker => app.drop_marker(),
        Action::DeleteLastMarker => app.delete_last_marker(),
        Action::CreateTake { segment, name } => app.create_take(segment, &name),
        Action::RenameTake { take_id, name } => app.rename_take(take_id, &name),
        Action::MergeSegments { source, target } => app.merge_segments(source, target),
        Action::SaveTemplate(name) => app.save_template(&name)?,
        Action::LoadTemplate(template) => app.load_template(&template),
        Action::ToggleArmed(channel) => app.toggle_armed(channel),
        Action::SetLabel(channel, label) => app.set_label(channel, label),
        Action::CycleWaveformWindow => app.cycle_waveform_window(),
    }
    Ok(())
}

/// Fire-and-forget dispatch — drops the result. Use when the caller
/// doesn't need to know whether the action succeeded.
pub fn fire(action: Action, app: &mut App) {
    let _ = dispatch(action, app);
}

fn toggle_playback(app: &mut App) {
    if app.transport.is_playing() {
        app.transport.stop_playback();
        return;
    }
    let whole_recording = 0..app.session.end_sample().unwrap_or(u64::MAX);
    let _ = app
        .transport
        .start_playback(&app.session, &app.mixer, whole_recording);
}
