use std::fs;
use std::path::{Path, PathBuf};

use crate::channel::Channel;
use crate::paths;
use crate::settings::Settings;
use crate::track::Track;

const TRACKS_DIR: &str = "tracks";
pub const SESSION_EXTENSION: &str = "bhsession";
/// What a session's file was called before sessions had their own type.
const OLD_SESSION_FILE: &str = "session.toml";
/// What can be rebuilt from the tracks, and so is safe to delete.
const CACHE_DIR: &str = "cache";
const PEAK_MAP_FILE: &str = "waveform.peaks";

/// Where a session lives on disk: its folder of tracks, the file that
/// opens it, and its folder of bounces. The bounces folder comes from
/// the settings unless the session has its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionFiles {
    dir: PathBuf,
    file: PathBuf,
    bounces: PathBuf,
}

impl SessionFiles {
    /// The session called `name`, found in (or to be written to) `dir`
    /// as `<name>.bhsession`.
    pub fn new(dir: PathBuf, name: &str, settings: &Settings) -> Self {
        SessionFiles {
            file: dir.join(file_for(name)),
            dir,
            bounces: settings.bounces_dir.join(paths::folder_safe(name)),
        }
    }

    /// The same files, for the session renamed `name`: its folder,
    /// file, and its bounces folder if named after it, as `rename`
    /// moved them.
    pub fn renamed(&self, name: &str, bounces_too: bool) -> Self {
        let folder = paths::folder_safe(name);
        let dir = self.dir.with_file_name(&folder);
        SessionFiles {
            file: dir.join(file_for(name)),
            dir,
            bounces: if bounces_too {
                self.bounces.with_file_name(&folder)
            } else {
                self.bounces.clone()
            },
        }
    }

    /// The same session, saved as `file` instead, for one whose file
    /// was renamed.
    pub fn saved_as(self, file: PathBuf) -> Self {
        SessionFiles { file, ..self }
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

    pub fn session_file(&self) -> &Path {
        &self.file
    }

    /// Where the session was saved before it had its own file type.
    pub fn old_session_file(&self) -> PathBuf {
        self.dir.join(OLD_SESSION_FILE)
    }

    pub fn peak_map(&self) -> PathBuf {
        self.dir.join(CACHE_DIR).join(PEAK_MAP_FILE)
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

fn file_for(name: &str) -> String {
    format!("{}.{SESSION_EXTENSION}", paths::folder_safe(name))
}

/// The file the session in `dir` was saved in: its `.bhsession`, or
/// the `session.toml` of one saved before those.
pub fn find_session_file(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|e| e == SESSION_EXTENSION))
        .or_else(|| Some(dir.join(OLD_SESSION_FILE)).filter(|path| path.is_file()))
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
            Path::new("/m/sessions/s1/s1.bhsession")
        );
        assert_eq!(
            files.peak_map(),
            Path::new("/m/sessions/s1/cache/waveform.peaks")
        );
    }

    #[test]
    fn a_session_is_found_by_its_own_file_or_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_session_file(dir.path()), None);
        fs::write(dir.path().join("session.toml"), "").unwrap();
        assert_eq!(
            find_session_file(dir.path()),
            Some(dir.path().join("session.toml"))
        );
        fs::write(dir.path().join("Renamed.bhsession"), "").unwrap();
        assert_eq!(
            find_session_file(dir.path()),
            Some(dir.path().join("Renamed.bhsession"))
        );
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
