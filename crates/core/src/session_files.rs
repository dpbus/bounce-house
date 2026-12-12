use std::path::{Path, PathBuf};

use crate::channel::Channel;
use crate::paths;
use crate::settings::Settings;
use crate::track::Track;

const TRACKS_DIR: &str = "tracks";
const SESSION_FILE: &str = "session.toml";
const PEAK_MAP_FILE: &str = "session.peaks";

/// Where a session lives on disk: its folder of tracks and saved state,
/// and its folder of bounces. The bounces folder comes from the
/// settings unless the session has its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionFiles {
    dir: PathBuf,
    bounces: PathBuf,
}

impl SessionFiles {
    /// The session called `name`, found in (or to be written to) `dir`.
    pub fn new(dir: PathBuf, name: &str, settings: &Settings) -> Self {
        SessionFiles {
            dir,
            bounces: settings.bounces_dir.join(name),
        }
    }

    /// The same session, bouncing to `bounces` instead.
    pub fn bouncing_to(self, bounces: PathBuf) -> Self {
        SessionFiles { bounces, ..self }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn bounces(&self) -> &Path {
        &self.bounces
    }

    pub fn session_file(&self) -> PathBuf {
        session_file_in(&self.dir)
    }

    pub fn peak_map(&self) -> PathBuf {
        self.dir.join(PEAK_MAP_FILE)
    }

    pub fn track(&self, track: &Track) -> PathBuf {
        self.dir.join(&track.file)
    }

    /// An unused MP3 path in the bounce folder for a take called
    /// `name`. `own` is the take's current file, which counts as free.
    pub fn bounce_for(&self, name: &str, own: Option<&Path>) -> PathBuf {
        paths::unique_mp3_path(&self.bounces, name, own)
    }

    /// Where `channel`'s track goes, relative to the session folder, as
    /// a `Track` records it.
    pub fn track_file(channel: &Channel) -> PathBuf {
        Path::new(TRACKS_DIR).join(track_filename(channel))
    }
}

pub fn session_file_in(dir: &Path) -> PathBuf {
    dir.join(SESSION_FILE)
}

fn track_filename(channel: &Channel) -> String {
    match channel.label.as_deref().map(str::trim) {
        Some(label) if !label.is_empty() => {
            format!(
                "ch{:02}-{}.wav",
                channel.number(),
                paths::filename_safe(label)
            )
        }
        _ => format!("ch{:02}.wav", channel.number()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounces_go_in_a_folder_named_after_the_session() {
        let settings = Settings {
            sessions_dir: "/m/sessions".into(),
            bounces_dir: "/m/bounces".into(),
            templates_dir: "/m/templates".into(),
        };
        let files = SessionFiles::new("/m/sessions/s1".into(), "s1", &settings);
        assert_eq!(files.bounces(), Path::new("/m/bounces/s1"));
        assert_eq!(
            files.session_file(),
            Path::new("/m/sessions/s1/session.toml")
        );
        assert_eq!(files.peak_map(), Path::new("/m/sessions/s1/session.peaks"));
    }

    #[test]
    fn track_filename_uses_label_when_present() {
        assert_eq!(
            track_filename(&Channel::fixture(7, Some("Kick"), true)),
            "ch08-Kick.wav"
        );
    }

    #[test]
    fn track_filename_counts_inputs_from_one() {
        assert_eq!(track_filename(&Channel::fixture(0, None, true)), "ch01.wav");
    }

    #[test]
    fn track_filename_omits_label_when_blank() {
        assert_eq!(track_filename(&Channel::fixture(3, None, true)), "ch04.wav");
        assert_eq!(
            track_filename(&Channel::fixture(3, Some("   "), true)),
            "ch04.wav"
        );
    }

    #[test]
    fn track_filename_sanitizes_unsafe_label_chars() {
        assert_eq!(
            track_filename(&Channel::fixture(0, Some("kick/snare"), true)),
            "ch01-kick_snare.wav"
        );
    }

    #[test]
    fn track_file_nests_under_tracks_dir() {
        assert_eq!(
            SessionFiles::track_file(&Channel::fixture(0, Some("Kick"), true)),
            PathBuf::from("tracks/ch01-Kick.wav")
        );
    }
}
