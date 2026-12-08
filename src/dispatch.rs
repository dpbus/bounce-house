use std::path::PathBuf;

use uuid::Uuid;

use crate::app::{App, AppError};
use crate::player::Seek;
use crate::template::Template;
use crate::timeline::{MergeDirection, SegmentId};

pub enum Action {
    StartRecording,
    StopRecording,
    Pause,
    Resume,
    TogglePlayback,
    PlaySegment {
        segment: SegmentId,
    },
    StopPlayback,
    Seek(Seek),
    OpenSession(PathBuf),
    GoHome,
    DropMarker,
    DeleteMarker,
    CreateTake {
        segment: SegmentId,
        name: String,
    },
    RenameTake {
        take_id: Uuid,
        name: String,
    },
    DeleteTake {
        take_id: Uuid,
    },
    MergeSegments {
        source: SegmentId,
        target: MergeDirection,
    },
    SaveTemplate(String),
    LoadTemplate(Template),
    ToggleArmed(u16),
    SetLabel(u16, Option<String>),
    CycleWaveformWindow,
}

pub fn dispatch(action: Action, app: &mut App) -> Result<(), AppError> {
    match action {
        Action::StartRecording => app.start_recording()?,
        Action::StopRecording => app.stop_recording(),
        Action::Pause => app.pause()?,
        Action::Resume => app.resume()?,
        Action::TogglePlayback => app.toggle_playback()?,
        Action::PlaySegment { segment } => app.play_segment(segment)?,
        Action::StopPlayback => app.stop_playback(),
        Action::Seek(seek) => app.seek(seek)?,
        Action::OpenSession(dir) => app.open_session(&dir)?,
        Action::GoHome => app.go_home()?,
        Action::DropMarker => app.drop_marker()?,
        Action::DeleteMarker => app.delete_marker()?,
        Action::CreateTake { segment, name } => app.create_take(segment, &name),
        Action::RenameTake { take_id, name } => app.rename_take(take_id, &name),
        Action::DeleteTake { take_id } => app.delete_take(take_id),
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
