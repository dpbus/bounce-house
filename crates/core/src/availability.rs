use std::fmt;

use crate::app::App;
use crate::mode::TransportMode;
use crate::session::Session;

/// Something the user can ask for, without its details, so whether it's
/// available right now can be asked before choosing a segment or a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Record,
    Stop,
    Pause,
    Resume,
    Mark,
    Unmark,
    NameTake,
    Takes,
    Play,
    Seek,
    NewSession,
    OpenSession,
    EditScene,
    SaveTemplate,
    Settings,
    RemoveTrack,
    Rebounce,
    RenameSession,
}

/// Why a `Kind` can't happen right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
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

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unavailable::NotWhileRecording => "not while recording",
            Unavailable::NotWhilePlaying => "stop playback first",
            Unavailable::NotRecording => "not recording",
            Unavailable::Paused => "paused",
            Unavailable::NotPaused => "not paused",
            Unavailable::AlreadyRecorded => "already recorded",
            Unavailable::NothingArmed => "no channels armed",
            Unavailable::NoSegments => "no segments yet",
            Unavailable::NoMarkerToRemove => "no marker to remove",
            Unavailable::NotOnMarker => "no marker here",
            Unavailable::InsideTake => "inside a take: merge or rename it instead",
            Unavailable::TakeBoundary => "a take starts or ends here",
            Unavailable::NothingRecorded => "nothing recorded yet",
            Unavailable::NoOutputDevice => "no output device",
            Unavailable::NoSession => "no session open",
            Unavailable::Bouncing => "wait for the bounces to finish",
            Unavailable::LastTrack => "a session keeps at least one track",
            Unavailable::OutputRateUnsupported { rate } => {
                return write!(f, "output can't play {} kHz", *rate as f32 / 1000.0);
            }
        })
    }
}

impl std::error::Error for Unavailable {}

impl Unavailable {
    /// Whether a key refused for this reason should leave the footer
    /// rather than show grayed: it won't become available in this
    /// session, or not until there's something to act on.
    pub fn hides(self) -> bool {
        matches!(
            self,
            Unavailable::AlreadyRecorded | Unavailable::NothingRecorded
        )
    }
}

/// The parts of the app's state the rules depend on.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    pub mode: TransportMode,
    pub recorded: bool,
    pub armed: bool,
    pub segments: bool,
    pub unbound_marker: bool,
    pub tracks: usize,
    /// Takes of this session still bouncing from its tracks.
    pub bouncing: bool,
}

impl App {
    pub fn check(&self, kind: Kind) -> Result<(), Unavailable> {
        check(kind, self.facts())
    }

    fn facts(&self) -> Facts {
        Facts {
            mode: self.transport(),
            recorded: self.session().is_some_and(Session::has_recording),
            armed: self
                .recorder()
                .is_some_and(|r| r.scene.armed().next().is_some()),
            segments: self
                .session()
                .is_some_and(|s| s.timeline().last_segment().is_some()),
            unbound_marker: self.has_unbound_marker(),
            tracks: self.session().map_or(0, |s| s.tracks().len()),
            bouncing: self
                .session()
                .is_some_and(|s| self.bouncer.is_busy(s.dir())),
        }
    }
}

/// The one place that says what can happen when.
pub fn check(kind: Kind, facts: Facts) -> Result<(), Unavailable> {
    use Unavailable::*;
    let playing = facts.mode == TransportMode::Playing;
    let paused = facts.mode == TransportMode::Paused;
    let rolling = paused || facts.mode == TransportMode::Recording;
    let refusal = match kind {
        Kind::Record if rolling => Some(NotWhileRecording),
        Kind::Record if playing => Some(NotWhilePlaying),
        Kind::Record if facts.recorded => Some(AlreadyRecorded),
        Kind::Record if !facts.armed => Some(NothingArmed),
        Kind::Stop | Kind::Pause | Kind::Resume if !rolling => Some(NotRecording),
        Kind::Pause if paused => Some(Paused),
        Kind::Resume if !paused => Some(NotPaused),
        Kind::Mark if paused => Some(Paused),
        Kind::Mark | Kind::Unmark if !rolling && !facts.recorded => Some(NothingRecorded),
        Kind::Unmark if rolling && !facts.unbound_marker => Some(NoMarkerToRemove),
        Kind::NameTake | Kind::Takes if !facts.segments => Some(NoSegments),
        Kind::Play if rolling => Some(NotWhileRecording),
        Kind::Play if !facts.recorded => Some(NothingRecorded),
        Kind::Seek if rolling => Some(NotWhileRecording),
        Kind::Seek if !facts.recorded => Some(NothingRecorded),
        Kind::NewSession | Kind::OpenSession if rolling => Some(NotWhileRecording),
        Kind::EditScene if rolling => Some(NotWhileRecording),
        Kind::EditScene if facts.recorded => Some(AlreadyRecorded),
        Kind::SaveTemplate | Kind::Settings if rolling => Some(NotWhileRecording),
        Kind::SaveTemplate | Kind::Settings if playing => Some(NotWhilePlaying),
        Kind::SaveTemplate if facts.recorded => Some(AlreadyRecorded),
        Kind::RemoveTrack if rolling => Some(NotWhileRecording),
        Kind::RemoveTrack if !facts.recorded => Some(NothingRecorded),
        Kind::RemoveTrack if facts.bouncing => Some(Bouncing),
        Kind::RemoveTrack if facts.tracks < 2 => Some(LastTrack),
        Kind::Rebounce if rolling => Some(NotWhileRecording),
        Kind::Rebounce if !facts.recorded => Some(NothingRecorded),
        Kind::RenameSession if rolling => Some(NotWhileRecording),
        Kind::RenameSession if facts.bouncing => Some(Bouncing),
        _ => None,
    };
    refusal.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_to_record() -> Facts {
        Facts {
            mode: TransportMode::Idle,
            recorded: false,
            armed: true,
            segments: false,
            unbound_marker: false,
            tracks: 2,
            bouncing: false,
        }
    }

    fn recording() -> Facts {
        Facts {
            mode: TransportMode::Recording,
            ..ready_to_record()
        }
    }

    fn reviewing() -> Facts {
        Facts {
            recorded: true,
            segments: true,
            ..ready_to_record()
        }
    }

    #[test]
    fn record_needs_an_armed_channel_and_a_fresh_session() {
        assert_eq!(check(Kind::Record, ready_to_record()), Ok(()));
        let unarmed = Facts {
            armed: false,
            ..ready_to_record()
        };
        assert_eq!(check(Kind::Record, unarmed), Err(Unavailable::NothingArmed));
        assert_eq!(
            check(Kind::Record, reviewing()),
            Err(Unavailable::AlreadyRecorded)
        );
    }

    #[test]
    fn stop_and_pause_need_a_recording_in_progress() {
        for kind in [Kind::Stop, Kind::Pause] {
            assert_eq!(check(kind, recording()), Ok(()));
            assert_eq!(check(kind, reviewing()), Err(Unavailable::NotRecording));
        }
    }

    #[test]
    fn pause_and_resume_each_work_one_way() {
        let paused = Facts {
            mode: TransportMode::Paused,
            ..recording()
        };
        assert_eq!(check(Kind::Pause, recording()), Ok(()));
        assert_eq!(check(Kind::Pause, paused), Err(Unavailable::Paused));
        assert_eq!(check(Kind::Resume, paused), Ok(()));
        assert_eq!(
            check(Kind::Resume, recording()),
            Err(Unavailable::NotPaused)
        );
    }

    #[test]
    fn a_session_is_renamed_before_or_after_recording_but_not_while_bouncing() {
        assert_eq!(check(Kind::RenameSession, ready_to_record()), Ok(()));
        assert_eq!(check(Kind::RenameSession, reviewing()), Ok(()));
        assert_eq!(
            check(Kind::RenameSession, recording()),
            Err(Unavailable::NotWhileRecording)
        );
        let bouncing = Facts {
            bouncing: true,
            ..reviewing()
        };
        assert_eq!(
            check(Kind::RenameSession, bouncing),
            Err(Unavailable::Bouncing)
        );
    }

    #[test]
    fn a_track_is_removed_in_review_once_bouncing_is_done_and_others_remain() {
        assert_eq!(check(Kind::RemoveTrack, reviewing()), Ok(()));
        assert_eq!(
            check(Kind::RemoveTrack, recording()),
            Err(Unavailable::NotWhileRecording)
        );
        assert_eq!(
            check(Kind::RemoveTrack, ready_to_record()),
            Err(Unavailable::NothingRecorded)
        );
        let bouncing = Facts {
            bouncing: true,
            ..reviewing()
        };
        assert_eq!(
            check(Kind::RemoveTrack, bouncing),
            Err(Unavailable::Bouncing)
        );
        let one_track = Facts {
            tracks: 1,
            ..reviewing()
        };
        assert_eq!(
            check(Kind::RemoveTrack, one_track),
            Err(Unavailable::LastTrack)
        );
    }

    #[test]
    fn marks_wait_while_paused() {
        let paused = Facts {
            mode: TransportMode::Paused,
            ..recording()
        };
        assert_eq!(check(Kind::Mark, recording()), Ok(()));
        assert_eq!(check(Kind::Mark, paused), Err(Unavailable::Paused));
    }

    #[test]
    fn unmark_needs_a_marker_without_a_take() {
        assert_eq!(
            check(Kind::Unmark, recording()),
            Err(Unavailable::NoMarkerToRemove)
        );
        let marked = Facts {
            unbound_marker: true,
            ..recording()
        };
        assert_eq!(check(Kind::Unmark, marked), Ok(()));
    }

    #[test]
    fn takes_need_a_segment() {
        assert_eq!(
            check(Kind::Takes, recording()),
            Err(Unavailable::NoSegments)
        );
        assert_eq!(check(Kind::Takes, reviewing()), Ok(()));
    }

    #[test]
    fn scene_is_fixed_once_recorded() {
        assert_eq!(check(Kind::EditScene, ready_to_record()), Ok(()));
        assert_eq!(
            check(Kind::EditScene, reviewing()),
            Err(Unavailable::AlreadyRecorded)
        );
        assert_eq!(
            check(Kind::EditScene, recording()),
            Err(Unavailable::NotWhileRecording)
        );
    }

    #[test]
    fn templates_save_from_a_session_still_being_set_up() {
        assert_eq!(check(Kind::SaveTemplate, ready_to_record()), Ok(()));
        assert_eq!(
            check(Kind::SaveTemplate, reviewing()),
            Err(Unavailable::AlreadyRecorded)
        );
    }

    #[test]
    fn sessions_change_only_when_not_recording() {
        for kind in [Kind::NewSession, Kind::OpenSession] {
            assert_eq!(check(kind, reviewing()), Ok(()));
            assert_eq!(
                check(kind, recording()),
                Err(Unavailable::NotWhileRecording)
            );
        }
    }

    #[test]
    fn marking_works_while_recording_or_in_review() {
        assert_eq!(check(Kind::Mark, reviewing()), Ok(()));
        assert_eq!(check(Kind::Unmark, reviewing()), Ok(()));
        assert_eq!(
            check(Kind::Mark, ready_to_record()),
            Err(Unavailable::NothingRecorded)
        );
    }

    #[test]
    fn seeking_is_for_a_finished_recording() {
        assert_eq!(check(Kind::Seek, reviewing()), Ok(()));
        assert_eq!(
            check(Kind::Seek, ready_to_record()),
            Err(Unavailable::NothingRecorded)
        );
        assert_eq!(
            check(Kind::Seek, recording()),
            Err(Unavailable::NotWhileRecording)
        );
    }

    #[test]
    fn play_needs_a_finished_recording() {
        assert_eq!(check(Kind::Play, reviewing()), Ok(()));
        assert_eq!(
            check(Kind::Play, ready_to_record()),
            Err(Unavailable::NothingRecorded)
        );
        assert_eq!(
            check(Kind::Play, recording()),
            Err(Unavailable::NotWhileRecording)
        );
    }
}
