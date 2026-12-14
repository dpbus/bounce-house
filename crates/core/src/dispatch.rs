use std::path::PathBuf;

use uuid::Uuid;

use crate::app::{App, AppError};
use crate::audio::DeviceInfo;
use crate::player::Seek;
use crate::template::Template;
use crate::timeline::{MergeDirection, SegmentId};

pub enum Action {
    /// Opens `input` and starts a session on it, set up as `template`
    /// says.
    StartSession {
        input: DeviceInfo,
        template: Option<Template>,
    },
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
    /// Saves the template the last session changed back to its file.
    UpdateTemplate,
    SetFolders {
        sessions: String,
        bounces: String,
        templates: String,
    },
    ToggleArmed(u16),
    /// Deletes a recorded track in review, by its input's index.
    RemoveTrack(u16),
    RenameSession(String),
    /// Renames the session saved in the folder, open or not.
    RenameSavedSession {
        dir: PathBuf,
        name: String,
    },
    /// Bounces a take again in review, from the tracks as they are now.
    RebounceTake {
        take_id: Uuid,
    },
    RebounceAll,
    SetLabel(u16, Option<String>),
    SetWaveformWindow {
        secs: u64,
    },
}

pub fn dispatch(action: Action, app: &mut App) -> Result<(), AppError> {
    match action {
        Action::StartSession { input, template } => app.start_session(&input, template.as_ref())?,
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
        Action::UpdateTemplate => app.update_template()?,
        Action::SetFolders {
            sessions,
            bounces,
            templates,
        } => app.set_folders(&sessions, &bounces, &templates)?,
        Action::ToggleArmed(channel) => app.toggle_armed(channel),
        Action::RemoveTrack(index) => app.remove_track(index)?,
        Action::RenameSession(name) => app.rename_session(&name)?,
        Action::RenameSavedSession { dir, name } => app.rename_saved_session(&dir, &name)?,
        Action::RebounceTake { take_id } => app.rebounce(Some(take_id))?,
        Action::RebounceAll => app.rebounce(None)?,
        Action::SetLabel(channel, label) => app.set_label(channel, label),
        Action::SetWaveformWindow { secs } => app.set_waveform_window(secs),
    }
    Ok(())
}

/// Fire-and-forget dispatch — drops the result. Use when the caller
/// doesn't need to know whether the action succeeded.
pub fn fire(action: Action, app: &mut App) {
    let _ = dispatch(action, app);
}
