use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use bounce_core::availability::Kind;
use bounce_core::mode::TransportMode;
use bounce_core::player::Seek;

/// What a key asks for. The key handler carries it out once
/// `App::check` allows its `Kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    None,
    StartRecording,
    OpenConfirmStop,
    OpenConfirmQuit,
    OpenChannelPicker,
    /// C in review, where the channels are recorded tracks.
    OpenTracks,
    CycleWaveformWindow,
    TogglePlayback,
    DropMarker,
    MarkAndNameTake,
    NameSegment,
    OpenTakes,
    RebounceAll,
    OpenSessionPicker,
    NewSession,
    DeleteMarker,
    Pause,
    Resume,
    OpenSaveTemplate,
    OpenLoadTemplate,
    OpenSettings,
    OpenHelp,
    ScrollStripsLeft,
    ScrollStripsRight,
    Seek(Seek),
}

impl KeyAction {
    /// What `App::check` must allow first; `None` for keys that are
    /// always available.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            KeyAction::StartRecording => Kind::Record,
            KeyAction::OpenConfirmStop => Kind::Stop,
            KeyAction::Pause => Kind::Pause,
            KeyAction::Resume => Kind::Resume,
            KeyAction::DropMarker | KeyAction::MarkAndNameTake => Kind::Mark,
            KeyAction::DeleteMarker => Kind::Unmark,
            KeyAction::NameSegment => Kind::NameTake,
            KeyAction::OpenTakes => Kind::Takes,
            KeyAction::RebounceAll => Kind::Rebounce,
            KeyAction::TogglePlayback => Kind::Play,
            KeyAction::NewSession => Kind::NewSession,
            KeyAction::OpenSessionPicker => Kind::OpenSession,
            KeyAction::OpenChannelPicker | KeyAction::OpenLoadTemplate => Kind::EditScene,
            KeyAction::OpenSaveTemplate => Kind::SaveTemplate,
            KeyAction::OpenSettings => Kind::Settings,
            KeyAction::Seek(_) => Kind::Seek,
            KeyAction::None
            | KeyAction::OpenConfirmQuit
            | KeyAction::OpenTracks
            | KeyAction::CycleWaveformWindow
            | KeyAction::OpenHelp
            | KeyAction::ScrollStripsLeft
            | KeyAction::ScrollStripsRight => return None,
        })
    }
}

/// One key, with or without Ctrl, or Shift for keys that aren't
/// letters. Letters match either case.
#[derive(Clone, Copy, Debug)]
pub struct Chord {
    code: KeyCode,
    ctrl: bool,
    shift: bool,
}

const fn key(c: char) -> Chord {
    Chord {
        code: KeyCode::Char(c),
        ctrl: false,
        shift: false,
    }
}

const fn ctrl(c: char) -> Chord {
    Chord {
        code: KeyCode::Char(c),
        ctrl: true,
        shift: false,
    }
}

const fn special(code: KeyCode) -> Chord {
    Chord {
        code,
        ctrl: false,
        shift: false,
    }
}

const fn shift(code: KeyCode) -> Chord {
    Chord {
        code,
        ctrl: false,
        shift: true,
    }
}

const SPACE: Chord = key(' ');
const ESC: Chord = special(KeyCode::Esc);
const BACKSPACE: Chord = special(KeyCode::Backspace);

impl Chord {
    fn matches(&self, event: KeyEvent) -> bool {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        ctrl == self.ctrl
            && match (self.code, event.code) {
                (KeyCode::Char(a), KeyCode::Char(b)) => a.eq_ignore_ascii_case(&b),
                (a, b) => a == b && shift == self.shift,
            }
    }

    /// How the footer shows it: `^N`, `Space`, `R`.
    pub fn label(&self) -> String {
        let name = match self.code {
            KeyCode::Char(' ') => "Space".to_string(),
            KeyCode::Char(c) => c.to_ascii_uppercase().to_string(),
            KeyCode::Esc => "Esc".to_string(),
            KeyCode::Backspace => "Backspace".to_string(),
            KeyCode::Left => "←".to_string(),
            KeyCode::Right => "→".to_string(),
            KeyCode::Up => "↑".to_string(),
            KeyCode::Down => "↓".to_string(),
            other => format!("{other:?}"),
        };
        if self.ctrl {
            format!("^{name}")
        } else if self.shift {
            format!("⇧{name}")
        } else {
            name
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Recording,
    Playback,
    Sessions,
    Templates,
    Channels,
    App,
}

pub const HELP_GROUPS: [(Group, &str); 6] = [
    (Group::Recording, "Recording"),
    (Group::Sessions, "Sessions"),
    (Group::Templates, "Templates"),
    (Group::Channels, "Channels"),
    (Group::Playback, "Playback"),
    (Group::App, "App"),
];

pub struct Binding {
    pub keys: &'static [Chord],
    modes: &'static [TransportMode],
    pub action: KeyAction,
    /// Label in the footer, in table order.
    pub footer: Option<&'static str>,
    pub help: Option<(Group, &'static str)>,
}

use TransportMode::{Idle, Paused, Playing, Recording};

const ROLLING: &[TransportMode] = &[Recording, Paused];
const NOT_ROLLING: &[TransportMode] = &[Idle, Playing];
const ALWAYS: &[TransportMode] = &[Idle, Recording, Paused, Playing];

/// Every key, once. Key handling, the footer and help all read it.
pub const BINDINGS: &[Binding] = &[
    Binding {
        keys: &[key('r')],
        modes: &[Idle],
        action: KeyAction::StartRecording,
        footer: Some("record"),
        help: Some((Group::Recording, "record")),
    },
    Binding {
        keys: &[ctrl('n')],
        modes: NOT_ROLLING,
        action: KeyAction::NewSession,
        footer: Some("new session"),
        help: Some((Group::Sessions, "home: start or open a session")),
    },
    Binding {
        keys: &[key('t')],
        modes: ROLLING,
        action: KeyAction::MarkAndNameTake,
        footer: Some("take"),
        help: Some((Group::Recording, "drop marker and name take")),
    },
    Binding {
        keys: &[SPACE],
        modes: ROLLING,
        action: KeyAction::DropMarker,
        footer: Some("mark"),
        help: Some((Group::Recording, "drop marker")),
    },
    Binding {
        keys: &[SPACE],
        modes: &[Idle],
        action: KeyAction::TogglePlayback,
        footer: Some("play"),
        help: Some((Group::Playback, "play / pause")),
    },
    Binding {
        keys: &[SPACE, ESC],
        modes: &[Playing],
        action: KeyAction::TogglePlayback,
        footer: Some("pause"),
        help: None,
    },
    Binding {
        keys: &[special(KeyCode::Left)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::By(-5)),
        footer: None,
        help: Some((Group::Playback, "back 5 s")),
    },
    Binding {
        keys: &[special(KeyCode::Right)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::By(5)),
        footer: None,
        help: Some((Group::Playback, "forward 5 s")),
    },
    Binding {
        keys: &[shift(KeyCode::Left)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::By(-30)),
        footer: None,
        help: Some((Group::Playback, "back 30 s")),
    },
    Binding {
        keys: &[shift(KeyCode::Right)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::By(30)),
        footer: None,
        help: Some((Group::Playback, "forward 30 s")),
    },
    Binding {
        keys: &[special(KeyCode::Up)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::PreviousMarker),
        footer: None,
        help: Some((Group::Playback, "previous marker")),
    },
    Binding {
        keys: &[special(KeyCode::Down)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::NextMarker),
        footer: None,
        help: Some((Group::Playback, "next marker")),
    },
    Binding {
        keys: &[special(KeyCode::Home)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::Start),
        footer: None,
        help: Some((Group::Playback, "to the start")),
    },
    Binding {
        keys: &[special(KeyCode::End)],
        modes: NOT_ROLLING,
        action: KeyAction::Seek(Seek::End),
        footer: None,
        help: Some((Group::Playback, "to the end")),
    },
    Binding {
        keys: &[key('m')],
        modes: NOT_ROLLING,
        action: KeyAction::DropMarker,
        footer: Some("mark"),
        help: Some((Group::Playback, "drop marker at the playhead")),
    },
    Binding {
        keys: &[key('t')],
        modes: NOT_ROLLING,
        action: KeyAction::MarkAndNameTake,
        footer: None,
        help: Some((Group::Playback, "drop marker and name the take before it")),
    },
    Binding {
        keys: &[BACKSPACE],
        modes: ROLLING,
        action: KeyAction::DeleteMarker,
        footer: Some("unmark"),
        help: Some((Group::Recording, "unmark last marker")),
    },
    Binding {
        keys: &[BACKSPACE],
        modes: &[Idle],
        action: KeyAction::DeleteMarker,
        footer: None,
        help: Some((Group::Playback, "remove the marker at the playhead")),
    },
    Binding {
        keys: &[key('n')],
        modes: ALWAYS,
        action: KeyAction::NameSegment,
        footer: Some("name take"),
        help: Some((Group::Recording, "name or rename the take you're on")),
    },
    Binding {
        keys: &[key('l')],
        modes: ALWAYS,
        action: KeyAction::OpenTakes,
        footer: Some("takes"),
        help: Some((Group::Recording, "takes: name, rename, merge, play")),
    },
    Binding {
        keys: &[ctrl('b')],
        modes: &[Idle],
        action: KeyAction::RebounceAll,
        footer: None,
        help: Some((Group::Recording, "bounce every take again")),
    },
    Binding {
        keys: &[key('p')],
        modes: &[Recording],
        action: KeyAction::Pause,
        footer: Some("pause"),
        help: Some((Group::Recording, "pause / resume")),
    },
    Binding {
        keys: &[key('p')],
        modes: &[Paused],
        action: KeyAction::Resume,
        footer: Some("resume"),
        help: None,
    },
    Binding {
        keys: &[ESC, key('r')],
        modes: ROLLING,
        action: KeyAction::OpenConfirmStop,
        footer: Some("stop"),
        help: Some((Group::Recording, "stop (y to confirm)")),
    },
    Binding {
        keys: &[ctrl('o')],
        modes: NOT_ROLLING,
        action: KeyAction::OpenSessionPicker,
        footer: Some("open"),
        help: Some((Group::Sessions, "open a past session")),
    },
    Binding {
        keys: &[ctrl('s')],
        modes: &[Idle],
        action: KeyAction::OpenSaveTemplate,
        footer: None,
        help: Some((Group::Templates, "save as template")),
    },
    Binding {
        keys: &[ctrl('l')],
        modes: &[Idle],
        action: KeyAction::OpenLoadTemplate,
        footer: None,
        help: Some((Group::Templates, "load template")),
    },
    Binding {
        keys: &[key('c')],
        modes: &[Idle],
        action: KeyAction::OpenChannelPicker,
        footer: None,
        help: Some((Group::Channels, "channel picker, or in review the tracks")),
    },
    Binding {
        keys: &[key('w')],
        modes: ALWAYS,
        action: KeyAction::CycleWaveformWindow,
        footer: None,
        help: Some((Group::App, "cycle waveform window")),
    },
    Binding {
        keys: &[key('[')],
        modes: ALWAYS,
        action: KeyAction::ScrollStripsLeft,
        footer: None,
        help: None,
    },
    Binding {
        keys: &[key(']')],
        modes: ALWAYS,
        action: KeyAction::ScrollStripsRight,
        footer: None,
        help: None,
    },
    Binding {
        keys: &[key(',')],
        modes: &[Idle],
        action: KeyAction::OpenSettings,
        footer: None,
        help: Some((Group::App, "settings")),
    },
    Binding {
        keys: &[key('q'), ESC],
        modes: &[Idle],
        action: KeyAction::OpenConfirmQuit,
        footer: None,
        help: Some((Group::App, "quit")),
    },
    Binding {
        keys: &[key('?')],
        modes: ALWAYS,
        action: KeyAction::OpenHelp,
        footer: None,
        help: Some((Group::App, "open this help")),
    },
];

/// What `event` asks for in `mode`.
pub fn action_for(mode: TransportMode, event: KeyEvent) -> KeyAction {
    BINDINGS
        .iter()
        .find(|b| b.modes.contains(&mode) && b.keys.iter().any(|k| k.matches(event)))
        .map_or(KeyAction::None, |b| b.action)
}

/// The bindings the footer lists in `mode`, in order.
pub fn footer_bindings(mode: TransportMode) -> impl Iterator<Item = &'static Binding> {
    BINDINGS
        .iter()
        .filter(move |b| b.footer.is_some() && b.modes.contains(&mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_means_two_things_in_one_mode() {
        for mode in ALWAYS {
            let in_mode: Vec<&Binding> =
                BINDINGS.iter().filter(|b| b.modes.contains(mode)).collect();
            for (i, a) in in_mode.iter().enumerate() {
                for b in &in_mode[i + 1..] {
                    for ka in a.keys {
                        for kb in b.keys {
                            assert!(
                                !(ka.code == kb.code && ka.ctrl == kb.ctrl && ka.shift == kb.shift),
                                "{} bound twice in {mode:?}",
                                ka.label()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn labels_read_like_the_keyboard() {
        assert_eq!(ctrl('n').label(), "^N");
        assert_eq!(SPACE.label(), "Space");
        assert_eq!(key('r').label(), "R");
    }

    #[test]
    fn footer_follows_the_mode() {
        let labels =
            |mode| -> Vec<&str> { footer_bindings(mode).filter_map(|b| b.footer).collect() };
        assert_eq!(
            labels(Recording),
            [
                "take",
                "mark",
                "unmark",
                "name take",
                "takes",
                "pause",
                "stop"
            ]
        );
        assert_eq!(labels(Paused)[5], "resume");
        assert_eq!(
            labels(Idle),
            [
                "record",
                "new session",
                "play",
                "mark",
                "name take",
                "takes",
                "open"
            ]
        );
    }
}
