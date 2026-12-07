use crate::player::Player;
use crate::recorder::Recorder;

/// What the deck is doing with its session: setting up and recording
/// it, or reviewing it once recorded. Only one set of gear is open.
pub enum Mode {
    Live(Recorder),
    Review(Player),
}

/// Where the transport is, which decides which keys mean what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportMode {
    Idle,
    Recording,
    Paused,
    Playing,
}

impl Mode {
    pub fn transport(&self) -> TransportMode {
        match self {
            Mode::Live(recorder) => match recorder.capture() {
                Some(c) if c.is_paused() => TransportMode::Paused,
                Some(_) => TransportMode::Recording,
                None => TransportMode::Idle,
            },
            Mode::Review(player) if player.is_playing() => TransportMode::Playing,
            Mode::Review(_) => TransportMode::Idle,
        }
    }

    pub fn recorder(&self) -> Option<&Recorder> {
        match self {
            Mode::Live(recorder) => Some(recorder),
            Mode::Review(_) => None,
        }
    }

    pub fn recorder_mut(&mut self) -> Option<&mut Recorder> {
        match self {
            Mode::Live(recorder) => Some(recorder),
            Mode::Review(_) => None,
        }
    }

    pub fn player(&self) -> Option<&Player> {
        match self {
            Mode::Review(player) => Some(player),
            Mode::Live(_) => None,
        }
    }

    pub fn player_mut(&mut self) -> Option<&mut Player> {
        match self {
            Mode::Review(player) => Some(player),
            Mode::Live(_) => None,
        }
    }
}
