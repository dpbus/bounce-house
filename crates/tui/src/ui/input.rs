use crossterm::event::KeyEvent;

use bounce_core::app::{App, AppError};
use bounce_core::dispatch::{Action, dispatch};
use bounce_core::level_history::WAVEFORM_WINDOWS_SECS;

use crate::ui::keymap::{KeyAction, action_for};
use crate::ui::modals::{
    ActiveModal, ChannelPickerModal, HelpModal, LoadTemplateModal, SaveTemplateModal,
    SessionPickerModal, SettingsModal, TakesModal, TracksModal,
};
use crate::ui::panels::channel_strips;
use crate::ui::view::View;

pub enum Outcome {
    Continue,
    Quit,
}

pub fn handle(key: KeyEvent, app: &mut App, view: &mut View) -> Outcome {
    let action = match action_for(app.transport(), key) {
        KeyAction::OpenChannelPicker if app.is_reviewing() => KeyAction::OpenTracks,
        action => action,
    };
    match action.kind().map(|kind| app.check(kind)) {
        Some(Err(why)) => view.flash_refusal(why),
        _ => apply(app, view, action),
    }
    Outcome::Continue
}

/// Carries out `action`, flashing why if it was refused.
pub(crate) fn send(action: Action, app: &mut App, view: &mut View) {
    try_send(action, app, view);
}

/// `send`, saying whether it went through.
fn try_send(action: Action, app: &mut App, view: &mut View) -> bool {
    match dispatch(action, app) {
        Ok(()) => true,
        Err(AppError::Unavailable(why)) => {
            view.flash_refusal(why);
            false
        }
        Err(_) => false,
    }
}

/// Names the last segment while recording, or in review the one the
/// playhead is in.
fn open_naming(app: &App, view: &mut View) {
    let Some(timeline) = app.session().map(|s| s.timeline()) else {
        return;
    };
    let segment = match app.player() {
        Some(player) => timeline.segment_at(player.playhead()),
        None => timeline.last_segment(),
    };
    if let Some(segment) = segment {
        view.open_modal(ActiveModal::Takes(TakesModal::naming(timeline, segment)));
    }
}

/// Names the segment a marker just closed: the last one while
/// recording, or in review the one ending on the marker behind the
/// playhead, which may have moved on since.
fn open_naming_for_marked(app: &App, view: &mut View) {
    let Some(timeline) = app.session().map(|s| s.timeline()) else {
        return;
    };
    let segment = match app.player() {
        Some(player) => timeline
            .markers()
            .iter()
            .map(|m| m.sample)
            .filter(|&m| m <= player.playhead())
            .max()
            .and_then(|m| timeline.segment_ending_at(m)),
        None => timeline.last_segment(),
    };
    if let Some(segment) = segment {
        view.open_modal(ActiveModal::Takes(TakesModal::naming(timeline, segment)));
    }
}

fn apply(app: &mut App, view: &mut View, action: KeyAction) {
    match action {
        KeyAction::None => {}
        KeyAction::StartRecording => send(Action::StartRecording, app, view),
        KeyAction::OpenConfirmStop => view.open_confirm_stop(),
        KeyAction::OpenConfirmQuit => view.open_confirm_quit(),
        KeyAction::CycleWaveformWindow => {
            if let Some(recorder) = app.recorder() {
                let secs = next_window(recorder.level_history.window_secs());
                send(Action::SetWaveformWindow { secs }, app, view);
            }
        }
        KeyAction::TogglePlayback => send(Action::TogglePlayback, app, view),
        KeyAction::DropMarker => send(Action::DropMarker, app, view),
        KeyAction::MarkAndNameTake => {
            if try_send(Action::DropMarker, app, view) {
                open_naming_for_marked(app, view);
            }
        }
        KeyAction::NameSegment => open_naming(app, view),
        KeyAction::NewSession => send(Action::GoHome, app, view),
        KeyAction::RebounceAll => send(Action::RebounceAll, app, view),
        KeyAction::OpenSessionPicker => {
            view.open_modal(ActiveModal::SessionPicker(SessionPickerModal::new(app)));
        }
        KeyAction::OpenTakes => {
            if let Some(session) = app.session() {
                let modal = TakesModal::new(session.timeline());
                view.open_modal(ActiveModal::Takes(modal));
            }
        }
        KeyAction::DeleteMarker => send(Action::DeleteMarker, app, view),
        KeyAction::Pause => send(Action::Pause, app, view),
        KeyAction::Resume => send(Action::Resume, app, view),
        KeyAction::OpenChannelPicker => {
            view.open_modal(ActiveModal::ChannelPicker(ChannelPickerModal::new()));
        }
        KeyAction::OpenTracks => view.open_modal(ActiveModal::Tracks(TracksModal::new())),
        KeyAction::OpenSaveTemplate => {
            view.open_modal(ActiveModal::SaveTemplate(SaveTemplateModal::new()));
        }
        KeyAction::OpenLoadTemplate => {
            view.open_modal(ActiveModal::LoadTemplate(LoadTemplateModal::new(
                app.list_templates(),
            )));
        }
        KeyAction::OpenSettings => {
            view.open_modal(ActiveModal::Settings(Box::new(SettingsModal::new(
                app.settings(),
            ))));
        }
        KeyAction::OpenHelp => {
            view.open_modal(ActiveModal::Help(HelpModal::new()));
        }
        KeyAction::Seek(seek) => send(Action::Seek(seek), app, view),
        KeyAction::ScrollStripsLeft => view.channel_strips.scroll_left(1),
        KeyAction::ScrollStripsRight => view
            .channel_strips
            .scroll_right(1, channel_strips::strip_count(app)),
    }
}

/// The next waveform length after `secs`, back to the shortest after
/// the longest.
fn next_window(secs: u64) -> u64 {
    let i = WAVEFORM_WINDOWS_SECS
        .iter()
        .position(|&w| w == secs)
        .unwrap_or(0);
    WAVEFORM_WINDOWS_SECS[(i + 1) % WAVEFORM_WINDOWS_SECS.len()]
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyModifiers};

    use super::*;

    #[test]
    fn next_window_steps_up_and_wraps() {
        assert_eq!(next_window(10), 30);
        assert_eq!(next_window(1800), 10);
    }
    use bounce_core::availability::Kind;
    use bounce_core::mode::TransportMode;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    #[test]
    fn idle_r_starts_recording() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('r'))),
            KeyAction::StartRecording
        );
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('R'))),
            KeyAction::StartRecording
        );
    }

    #[test]
    fn idle_q_or_esc_opens_quit_confirm() {
        for code in [KeyCode::Char('q'), KeyCode::Char('Q'), KeyCode::Esc] {
            assert_eq!(
                action_for(TransportMode::Idle, key(code)),
                KeyAction::OpenConfirmQuit,
                "unexpected for {code:?}"
            );
        }
    }

    #[test]
    fn idle_c_opens_channel_picker() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('c'))),
            KeyAction::OpenChannelPicker
        );
    }

    #[test]
    fn l_opens_takes_while_idle_recording_or_paused() {
        for mode in [
            TransportMode::Idle,
            TransportMode::Recording,
            TransportMode::Paused,
        ] {
            assert_eq!(
                action_for(mode, key(KeyCode::Char('l'))),
                KeyAction::OpenTakes,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn ctrl_o_opens_sessions_when_idle_or_playing() {
        for mode in [TransportMode::Idle, TransportMode::Playing] {
            assert_eq!(
                action_for(mode, ctrl(KeyCode::Char('o'))),
                KeyAction::OpenSessionPicker,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn r_and_channel_picker_are_checked_as_record_and_scene_edits() {
        assert_eq!(KeyAction::StartRecording.kind(), Some(Kind::Record));
        assert_eq!(KeyAction::OpenChannelPicker.kind(), Some(Kind::EditScene));
        assert_eq!(KeyAction::OpenHelp.kind(), None);
    }

    #[test]
    fn ctrl_n_starts_a_new_session_when_idle_or_playing() {
        for mode in [TransportMode::Idle, TransportMode::Playing] {
            assert_eq!(
                action_for(mode, ctrl(KeyCode::Char('n'))),
                KeyAction::NewSession,
                "{mode:?}"
            );
        }
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('n'))),
            KeyAction::NameSegment,
            "plain N still names a take"
        );
    }

    #[test]
    fn ctrl_n_does_nothing_while_recording_or_paused() {
        for mode in [TransportMode::Recording, TransportMode::Paused] {
            assert_eq!(
                action_for(mode, ctrl(KeyCode::Char('n'))),
                KeyAction::None,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn ctrl_o_does_nothing_while_recording_or_paused() {
        for mode in [TransportMode::Recording, TransportMode::Paused] {
            assert_eq!(
                action_for(mode, ctrl(KeyCode::Char('o'))),
                KeyAction::None,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn l_opens_takes_while_playing() {
        assert_eq!(
            action_for(TransportMode::Playing, key(KeyCode::Char('l'))),
            KeyAction::OpenTakes
        );
    }

    #[test]
    fn ctrl_l_still_loads_template_when_idle() {
        assert_eq!(
            action_for(TransportMode::Idle, ctrl(KeyCode::Char('l'))),
            KeyAction::OpenLoadTemplate
        );
    }

    #[test]
    fn idle_n_names_last_segment() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('n'))),
            KeyAction::NameSegment
        );
    }

    #[test]
    fn idle_ctrl_s_opens_save_template() {
        assert_eq!(
            action_for(TransportMode::Idle, ctrl(KeyCode::Char('s'))),
            KeyAction::OpenSaveTemplate
        );
        // Bare 's' should not.
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('s'))),
            KeyAction::None
        );
    }

    #[test]
    fn idle_ctrl_l_opens_load_template() {
        assert_eq!(
            action_for(TransportMode::Idle, ctrl(KeyCode::Char('l'))),
            KeyAction::OpenLoadTemplate
        );
    }

    #[test]
    fn idle_comma_opens_settings() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char(','))),
            KeyAction::OpenSettings
        );
    }

    #[test]
    fn idle_question_opens_help() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('?'))),
            KeyAction::OpenHelp
        );
    }

    #[test]
    fn idle_w_cycles_waveform_window() {
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('w'))),
            KeyAction::CycleWaveformWindow
        );
    }

    #[test]
    fn idle_p_does_nothing() {
        // Pause only meaningful while recording.
        assert_eq!(
            action_for(TransportMode::Idle, key(KeyCode::Char('p'))),
            KeyAction::None
        );
    }

    #[test]
    fn idle_unmapped_keys_yield_none() {
        for code in [KeyCode::Char('x'), KeyCode::Tab, KeyCode::F(1)] {
            assert_eq!(
                action_for(TransportMode::Idle, key(code)),
                KeyAction::None,
                "unexpected for {code:?}"
            );
        }
    }

    #[test]
    fn recording_r_or_esc_opens_stop_confirm() {
        for code in [KeyCode::Char('r'), KeyCode::Char('R'), KeyCode::Esc] {
            assert_eq!(
                action_for(TransportMode::Recording, key(code)),
                KeyAction::OpenConfirmStop,
                "unexpected for {code:?}"
            );
        }
    }

    #[test]
    fn recording_space_drops_marker() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char(' '))),
            KeyAction::DropMarker
        );
    }

    #[test]
    fn recording_t_marks_and_names_take() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('t'))),
            KeyAction::MarkAndNameTake
        );
    }

    #[test]
    fn recording_n_names_last_segment() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('n'))),
            KeyAction::NameSegment
        );
    }

    #[test]
    fn recording_p_pauses() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('p'))),
            KeyAction::Pause
        );
    }

    #[test]
    fn recording_backspace_deletes_last_marker() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Backspace)),
            KeyAction::DeleteMarker
        );
    }

    #[test]
    fn recording_q_does_nothing() {
        // While recording, q is intentionally not bound — user must stop first.
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('q'))),
            KeyAction::None
        );
    }

    #[test]
    fn recording_settings_and_templates_unbound() {
        // No mid-recording template/settings access.
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char(','))),
            KeyAction::None
        );
        assert_eq!(
            action_for(TransportMode::Recording, ctrl(KeyCode::Char('s'))),
            KeyAction::None
        );
        assert_eq!(
            action_for(TransportMode::Recording, ctrl(KeyCode::Char('l'))),
            KeyAction::None
        );
    }

    #[test]
    fn recording_w_still_cycles_waveform() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('w'))),
            KeyAction::CycleWaveformWindow
        );
    }

    #[test]
    fn recording_question_still_opens_help() {
        assert_eq!(
            action_for(TransportMode::Recording, key(KeyCode::Char('?'))),
            KeyAction::OpenHelp
        );
    }

    #[test]
    fn paused_p_resumes() {
        assert_eq!(
            action_for(TransportMode::Paused, key(KeyCode::Char('p'))),
            KeyAction::Resume
        );
    }

    #[test]
    fn paused_space_and_t_are_marks_that_check_refuses() {
        // Can't drop a marker on a frozen timeline; check says why.
        for code in [KeyCode::Char(' '), KeyCode::Char('t')] {
            let action = action_for(TransportMode::Paused, key(code));
            assert_eq!(action.kind(), Some(Kind::Mark), "for {code:?}");
        }
    }

    #[test]
    fn paused_n_still_names_last_segment() {
        // Naming an existing take is fine while paused.
        assert_eq!(
            action_for(TransportMode::Paused, key(KeyCode::Char('n'))),
            KeyAction::NameSegment
        );
    }

    #[test]
    fn paused_r_or_esc_still_opens_stop_confirm() {
        for code in [KeyCode::Char('r'), KeyCode::Char('R'), KeyCode::Esc] {
            assert_eq!(
                action_for(TransportMode::Paused, key(code)),
                KeyAction::OpenConfirmStop,
                "unexpected for {code:?}"
            );
        }
    }

    #[test]
    fn paused_backspace_still_deletes_last_marker() {
        assert_eq!(
            action_for(TransportMode::Paused, key(KeyCode::Backspace)),
            KeyAction::DeleteMarker
        );
    }

    #[test]
    fn paused_w_still_cycles_waveform() {
        assert_eq!(
            action_for(TransportMode::Paused, key(KeyCode::Char('w'))),
            KeyAction::CycleWaveformWindow
        );
    }

    #[test]
    fn playing_space_or_esc_stops_playback() {
        for code in [KeyCode::Char(' '), KeyCode::Esc] {
            assert_eq!(
                action_for(TransportMode::Playing, key(code)),
                KeyAction::TogglePlayback,
                "unexpected for {code:?}"
            );
        }
    }

    #[test]
    fn playing_w_still_cycles_waveform() {
        assert_eq!(
            action_for(TransportMode::Playing, key(KeyCode::Char('w'))),
            KeyAction::CycleWaveformWindow
        );
    }

    #[test]
    fn playing_question_still_opens_help() {
        assert_eq!(
            action_for(TransportMode::Playing, key(KeyCode::Char('?'))),
            KeyAction::OpenHelp
        );
    }

    #[test]
    fn playing_r_does_nothing() {
        // Can't start a recording while playback is live.
        assert_eq!(
            action_for(TransportMode::Playing, key(KeyCode::Char('r'))),
            KeyAction::None
        );
    }

    #[test]
    fn playing_settings_and_templates_unbound() {
        assert_eq!(
            action_for(TransportMode::Playing, key(KeyCode::Char(','))),
            KeyAction::None
        );
        assert_eq!(
            action_for(TransportMode::Playing, ctrl(KeyCode::Char('s'))),
            KeyAction::None
        );
        assert_eq!(
            action_for(TransportMode::Playing, ctrl(KeyCode::Char('l'))),
            KeyAction::None
        );
    }
}
