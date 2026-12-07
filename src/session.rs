use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::Local;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bounce::BounceEvent;
use crate::channel::Channel;
use crate::paths;
use crate::settings::Settings;
use crate::timeline::{BounceStatus, Merge, MergeDirection, Take, Timeline};
use crate::track::Track;
use crate::units::SampleRate;

const TRACKS_DIR: &str = "tracks";
const SESSION_FILE: &str = "session.toml";
const PEAK_MAP_FILE: &str = "session.peaks";

#[derive(Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    #[serde(skip)]
    pub bounces_dir: PathBuf,
    #[serde(skip)]
    pub bounces_filename_prefix: Option<String>,
    #[serde(skip)]
    dir: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_sample: Option<u64>,
    #[serde(flatten)]
    timeline: Timeline,
    #[serde(rename = "track", default)]
    tracks: Vec<Track>,
    /// Takes merged away this run whose bounces may still be in flight;
    /// their late Done events mean stale audio to delete.
    #[serde(skip)]
    merged_away_takes: HashSet<Uuid>,
    /// Opened from disk rather than recorded this run.
    #[serde(skip)]
    reopened: bool,
}

impl Session {
    pub fn new(sample_rate: SampleRate, settings: &Settings) -> Self {
        let name = Local::now().format("%Y-%m-%d-%H%M%S").to_string();
        let dir = settings.sessions_dir.join(&name);
        let bounces_dir = settings.bounces_dir.join(&name);
        Session {
            name,
            dir,
            bounces_dir,
            bounces_filename_prefix: None,
            tracks: Vec::new(),
            end_sample: None,
            timeline: Timeline::new(sample_rate),
            merged_away_takes: HashSet::new(),
            reopened: false,
        }
    }

    /// Reads the session saved in `dir`. Paths aren't stored in the
    /// file: `dir` is where it was found, and the bounces folder is
    /// derived as in `new`.
    pub fn load(dir: &Path, settings: &Settings) -> io::Result<Self> {
        let text = fs::read_to_string(dir.join(SESSION_FILE))?;
        let mut session: Session =
            toml::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        session.dir = dir.to_path_buf();
        session.bounces_dir = settings.bounces_dir.join(&session.name);
        session.reopened = true;
        Ok(session)
    }

    /// True for a past session opened from disk, as opposed to one
    /// recorded since the app started.
    pub fn is_reopened(&self) -> bool {
        self.reopened
    }

    /// Whether any take is still waiting on, or in the middle of, a bounce.
    pub fn has_bounces_in_flight(&self) -> bool {
        self.timeline.takes().iter().any(Take::has_bounce_in_flight)
    }

    /// Takes a session just loaded from disk saved mid-bounce: whatever
    /// was bouncing them ended with the last run. Only meaningful straight
    /// after `load`; on a live session these are still bouncing.
    pub fn takes_to_rebounce(&self) -> Vec<Take> {
        self.timeline
            .takes()
            .iter()
            .filter(|t| t.has_bounce_in_flight())
            .cloned()
            .collect()
    }

    pub fn fork_for_new_recording(&self, settings: &Settings) -> Self {
        Self::new(self.sample_rate(), settings)
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    pub fn sample_rate(&self) -> SampleRate {
        self.timeline.sample_rate()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn peak_map_path(&self) -> PathBuf {
        self.dir.join(PEAK_MAP_FILE)
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn end_sample(&self) -> Option<u64> {
        self.end_sample
    }

    pub fn has_recording(&self) -> bool {
        !self.tracks.is_empty()
    }

    pub fn recording_track_paths(&self) -> Vec<PathBuf> {
        self.tracks()
            .iter()
            .map(|t| self.dir.join(&t.file))
            .collect()
    }

    fn track_subpath(channel: &Channel) -> PathBuf {
        Path::new(TRACKS_DIR).join(track_filename(channel))
    }

    pub fn last_marker_unbound(&self) -> bool {
        self.timeline.last_marker_unbound()
    }

    pub fn drop_marker(&mut self, sample: u64) {
        self.timeline.mark(sample);
        self.persist();
    }

    pub fn delete_last_marker(&mut self) -> bool {
        let deleted = self.timeline.delete_last_marker();
        if deleted {
            self.persist();
        }
        deleted
    }

    pub fn create_take(&mut self, segment: usize, name: String) -> Option<Take> {
        let take = self.timeline.create_take(segment, name)?.clone();
        self.persist();
        Some(take)
    }

    /// Renames the take, and its MP3 if the bounce has finished. A bounce
    /// still in flight gets its file renamed when its Done event lands.
    pub fn rename_take(&mut self, take_id: Uuid, name: String) -> bool {
        if !self.timeline.rename_take(take_id, name) {
            return false;
        }
        self.sync_bounce_filename(take_id);
        self.persist();
        true
    }

    /// Merges a segment into its neighbour. Finished bounces of the
    /// replaced takes are deleted now; in-flight ones are deleted when
    /// their Done event finds the take gone.
    pub fn merge_segments(&mut self, source: usize, target: MergeDirection) -> Option<Merge> {
        let merge = self.timeline.merge_segments(source, target)?;
        for take in &merge.removed {
            match &take.bounce_path {
                Some(path) => {
                    let _ = std::fs::remove_file(path);
                }
                None => {
                    self.merged_away_takes.insert(take.id);
                }
            }
        }
        self.persist();
        Some(merge)
    }

    /// Renames a finished bounce's MP3 to match its take's name. On
    /// failure the take keeps pointing at the old file.
    fn sync_bounce_filename(&mut self, take_id: Uuid) {
        let Some(take) = self.timeline.take(take_id) else {
            return;
        };
        let (BounceStatus::Done, Some(from)) = (take.bounce_status, &take.bounce_path) else {
            return;
        };
        let to = paths::unique_mp3_path(
            &self.bounces_dir,
            self.bounces_filename_prefix.as_deref(),
            &take.name,
            Some(from),
        );
        if fs::rename(from, &to).is_ok() {
            self.timeline.set_bounce_path(take_id, to);
        }
    }

    pub fn apply_bounce_event(&mut self, take_id: Uuid, event: BounceEvent) {
        match event {
            BounceEvent::Started => {
                self.timeline
                    .set_bounce_status(take_id, BounceStatus::Bouncing);
            }
            BounceEvent::Done { path, name } => {
                if self.merged_away_takes.remove(&take_id) {
                    // Merged away mid-bounce, so this audio is stale.
                    let _ = std::fs::remove_file(&path);
                    return;
                }
                if self.timeline.take(take_id).is_none() {
                    // Belongs to another session; leave its file alone.
                    return;
                }
                self.timeline.set_bounce_path(take_id, path);
                self.timeline.set_bounce_status(take_id, BounceStatus::Done);
                let renamed_mid_bounce =
                    self.timeline.take(take_id).is_some_and(|t| t.name != name);
                if renamed_mid_bounce {
                    self.sync_bounce_filename(take_id);
                }
            }
            BounceEvent::Failed => {
                self.timeline
                    .set_bounce_status(take_id, BounceStatus::Failed);
            }
        }
        self.persist();
    }

    pub fn start_recording(&mut self, armed_channels: &[Channel]) -> Option<Vec<Track>> {
        if armed_channels.is_empty() {
            return None;
        }
        let tracks: Vec<Track> = armed_channels
            .iter()
            .map(|c| Track {
                index: c.index,
                label: c.label.clone(),
                file: Self::track_subpath(c),
            })
            .collect();
        self.tracks = tracks.clone();
        self.end_sample = None;
        self.timeline.mark(0);
        self.persist();
        Some(tracks)
    }

    /// Finishes a recording that a crash cut off before Stop. The disk
    /// writer flushed every track once a second, so the shortest track
    /// says how far the recording got. Unnamed markers past that are
    /// dropped; one bounding a take is kept, and the recording ends there.
    pub fn finish_interrupted_recording(&mut self) {
        if !self.has_recording() || self.end_sample.is_some() {
            return;
        }
        let Some(recorded) = self
            .recording_track_paths()
            .iter()
            .filter_map(|path| hound::WavReader::open(path).ok())
            .map(|reader| u64::from(reader.duration()))
            .min()
        else {
            return;
        };
        while self
            .timeline
            .markers()
            .last()
            .is_some_and(|m| m.sample > recorded)
            && self.timeline.delete_last_marker()
        {}
        let last_marker = self.timeline.markers().last().map_or(0, |m| m.sample);
        self.stop_recording(recorded.max(last_marker));
    }

    pub fn stop_recording(&mut self, end_sample: u64) {
        if self.has_recording() {
            self.end_sample = Some(end_sample);
        }
        self.timeline.mark(end_sample);
        self.persist();
    }

    fn persist(&self) {
        if !self.has_recording() {
            return;
        }
        let _ = fs::create_dir_all(&self.dir);
        let toml = match toml::to_string_pretty(self) {
            Ok(s) => s,
            Err(_) => return,
        };
        let final_path = self.dir.join(SESSION_FILE);
        let tmp = final_path.with_extension("toml.tmp");
        if fs::write(&tmp, &toml).is_ok() {
            let _ = fs::rename(&tmp, &final_path);
        }
    }
}

/// Every saved session under the sessions folder, newest first.
/// Folders without a readable session file are skipped.
pub fn list(settings: &Settings) -> io::Result<Vec<Session>> {
    let entries = match fs::read_dir(&settings.sessions_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut sessions: Vec<Session> = entries
        .flatten()
        .filter_map(|entry| Session::load(&entry.path(), settings).ok())
        .collect();
    // Names are timestamps, so reverse name order is newest first.
    sessions.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(sessions)
}

fn track_filename(channel: &Channel) -> String {
    match channel.label.as_deref().map(str::trim) {
        Some(label) if !label.is_empty() => {
            format!("ch{:02}-{}.wav", channel.index, paths::filename_safe(label))
        }
        _ => format!("ch{:02}.wav", channel.index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn settings_in(dir: &std::path::Path) -> Settings {
        Settings {
            sessions_dir: dir.join("sessions"),
            bounces_dir: dir.join("bounces"),
            templates_dir: dir.join("templates"),
        }
    }

    #[test]
    fn new_derives_paths_from_settings_and_name() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let session = Session::new(SampleRate(48_000), &settings);
        assert_eq!(session.dir, settings.sessions_dir.join(&session.name));
        assert_eq!(
            session.bounces_dir,
            settings.bounces_dir.join(&session.name)
        );
    }

    #[test]
    fn new_starts_empty() {
        let dir = tempdir().unwrap();
        let session = Session::new(SampleRate(48_000), &settings_in(dir.path()));
        assert!(!session.has_recording());
        assert!(session.end_sample().is_none());
        assert!(session.tracks().is_empty());
        assert!(session.timeline.markers().is_empty());
        assert!(session.timeline.takes().is_empty());
        assert!(session.bounces_filename_prefix.is_none());
    }

    #[test]
    fn sample_rate_delegates_to_timeline() {
        let dir = tempdir().unwrap();
        let session = Session::new(SampleRate(96_000), &settings_in(dir.path()));
        assert_eq!(session.sample_rate(), SampleRate(96_000));
    }

    #[test]
    fn start_recording_snapshots_provided_channels() {
        let dir = tempdir().unwrap();
        let mut session = Session::new(SampleRate(48_000), &settings_in(dir.path()));
        let armed = vec![Channel::fixture(0, Some("Kick"), true)];

        let recorded = session.start_recording(&armed).expect("non-empty");

        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].index, 0);
        assert_eq!(recorded[0].label.as_deref(), Some("Kick"));
        assert_eq!(recorded[0].file, PathBuf::from("tracks/ch00-Kick.wav"));

        assert!(session.has_recording());
        assert_eq!(session.tracks().len(), 1);
        assert!(session.end_sample().is_none());

        let markers: Vec<u64> = session
            .timeline
            .markers()
            .iter()
            .map(|m| m.sample)
            .collect();
        assert_eq!(markers, vec![0]);
    }

    #[test]
    fn start_recording_returns_none_when_empty() {
        let dir = tempdir().unwrap();
        let mut session = Session::new(SampleRate(48_000), &settings_in(dir.path()));
        assert!(session.start_recording(&[]).is_none());
        assert!(!session.has_recording());
        assert!(session.timeline.markers().is_empty());
    }

    #[test]
    fn stop_recording_stamps_end_sample_and_drops_end_mark() {
        let dir = tempdir().unwrap();
        let mut session = Session::new(SampleRate(48_000), &settings_in(dir.path()));
        let armed = vec![Channel::fixture(0, None, true)];
        session.start_recording(&armed).expect("armed");

        session.stop_recording(96_000);

        assert_eq!(session.end_sample(), Some(96_000));

        let markers: Vec<u64> = session
            .timeline
            .markers()
            .iter()
            .map(|m| m.sample)
            .collect();
        assert_eq!(markers, vec![0, 96_000]);
    }

    #[test]
    fn stop_recording_without_active_recording_still_marks_timeline() {
        // Defensive — no panic, marker still drops.
        let dir = tempdir().unwrap();
        let mut session = Session::new(SampleRate(48_000), &settings_in(dir.path()));
        session.stop_recording(48_000);
        assert!(!session.has_recording());
        assert!(session.end_sample().is_none());
        let markers: Vec<u64> = session
            .timeline
            .markers()
            .iter()
            .map(|m| m.sample)
            .collect();
        assert_eq!(markers, vec![48_000]);
    }

    #[test]
    fn fork_for_new_recording_preserves_sample_rate() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let original = Session::new(SampleRate(96_000), &settings);
        let forked = original.fork_for_new_recording(&settings);
        assert_eq!(forked.sample_rate(), SampleRate(96_000));
    }

    #[test]
    fn fork_for_new_recording_resets_recording_state() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut original = Session::new(SampleRate(48_000), &settings);
        let armed = vec![Channel::fixture(0, None, true)];
        original.start_recording(&armed).expect("armed");
        original.stop_recording(48_000);

        let forked = original.fork_for_new_recording(&settings);
        assert!(!forked.has_recording());
        assert!(forked.end_sample().is_none());
        assert!(forked.timeline.markers().is_empty());
        assert!(forked.timeline.takes().is_empty());
    }

    #[test]
    fn fork_for_new_recording_produces_distinct_dirs_when_seconds_differ() {
        // The timestamp-based name uses second resolution. If two forks
        // happen within the same second they'll collide — that's a real
        // limitation we accept (users don't fork twice per second).
        // This test guards the cross-second case.
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let original = Session::new(SampleRate(48_000), &settings);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let forked = original.fork_for_new_recording(&settings);
        assert_ne!(original.name, forked.name);
        assert_ne!(original.dir, forked.dir);
        assert_ne!(original.bounces_dir, forked.bounces_dir);
    }

    #[test]
    fn track_filename_uses_label_when_present() {
        assert_eq!(
            track_filename(&Channel::fixture(7, Some("Kick"), true)),
            "ch07-Kick.wav"
        );
    }

    #[test]
    fn track_filename_omits_label_when_blank() {
        assert_eq!(track_filename(&Channel::fixture(3, None, true)), "ch03.wav");
        assert_eq!(
            track_filename(&Channel::fixture(3, Some("   "), true)),
            "ch03.wav"
        );
    }

    #[test]
    fn track_filename_sanitizes_unsafe_label_chars() {
        assert_eq!(
            track_filename(&Channel::fixture(0, Some("kick/snare"), true)),
            "ch00-kick_snare.wav"
        );
    }

    #[test]
    fn track_subpath_nests_under_tracks_dir() {
        assert_eq!(
            Session::track_subpath(&Channel::fixture(0, Some("Kick"), true)),
            std::path::PathBuf::from("tracks/ch00-Kick.wav")
        );
    }

    fn read_session_toml(session: &Session) -> String {
        std::fs::read_to_string(session.dir().join("session.toml")).expect("read session.toml")
    }

    fn populated_session_in(dir: &std::path::Path) -> Session {
        let settings = settings_in(dir);
        let mut session = Session::new(SampleRate(48_000), &settings);
        let armed = vec![Channel::fixture(0, Some("Kick"), true)];
        session.start_recording(&armed).expect("non-empty");
        session
    }

    #[test]
    fn persist_no_op_when_dir_missing() {
        // Pre-recording state: dir doesn't exist yet, persist must not panic.
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = Session::new(SampleRate(48_000), &settings);
        // Trigger a path that calls persist (no dir yet).
        session.stop_recording(0);
        assert!(!session.dir().join("session.toml").exists());
    }

    #[test]
    fn persist_roundtrips_through_toml() {
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        session.drop_marker(48_000);
        session
            .create_take(0, "Verse".to_string())
            .expect("take created");
        session.stop_recording(96_000);

        let toml_text = read_session_toml(&session);
        let parsed: Session = toml::from_str(&toml_text).expect("roundtrip");

        assert_eq!(parsed.name, session.name);
        assert_eq!(parsed.end_sample(), session.end_sample());
        assert_eq!(parsed.sample_rate(), session.sample_rate());
        assert_eq!(parsed.tracks().len(), 1);
        assert_eq!(parsed.tracks()[0].label.as_deref(), Some("Kick"));
        assert_eq!(parsed.timeline().markers().len(), 3);
        assert_eq!(parsed.timeline().takes().len(), 1);
        assert_eq!(parsed.timeline().takes()[0].name, "Verse");
    }

    #[test]
    fn persist_writes_after_each_mutation() {
        // Drift protection: every public mutation that affects persisted
        // state must rewrite session.toml. New mutations need to be
        // added here or this test fails. We delete the file before each
        // call to prove the call itself recreates it (rather than
        // comparing content, which can revert across mutation pairs).
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        let toml = session.dir().join("session.toml");
        assert!(toml.exists(), "start_recording should write");

        std::fs::remove_file(&toml).unwrap();
        session.drop_marker(48_000);
        assert!(toml.exists(), "drop_marker should write");

        std::fs::remove_file(&toml).unwrap();
        session.create_take(0, "Verse".into()).expect("take");
        assert!(toml.exists(), "create_take should write");

        let take_id = session.timeline().takes()[0].id;

        std::fs::remove_file(&toml).unwrap();
        session.apply_bounce_event(take_id, BounceEvent::Started);
        assert!(toml.exists(), "apply_bounce_event(Started) should write");

        std::fs::remove_file(&toml).unwrap();
        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: PathBuf::from("/tmp/v.mp3"),
                name: "Verse".into(),
            },
        );
        assert!(toml.exists(), "apply_bounce_event(Done) should write");

        std::fs::remove_file(&toml).unwrap();
        session.rename_take(take_id, "Chorus".into());
        assert!(toml.exists(), "rename_take should write");

        session.drop_marker(60_000);
        std::fs::remove_file(&toml).unwrap();
        session.merge_segments(1, MergeDirection::Above);
        assert!(toml.exists(), "merge_segments should write");

        // Need an unbound marker before delete_last_marker can act.
        session.drop_marker(72_000);
        std::fs::remove_file(&toml).unwrap();
        session.delete_last_marker();
        assert!(toml.exists(), "delete_last_marker should write");

        std::fs::remove_file(&toml).unwrap();
        session.stop_recording(96_000);
        assert!(toml.exists(), "stop_recording should write");
    }

    /// A recording with one "Verse" take whose bounce has been written
    /// to a real file in the session's bounces dir.
    fn session_with_bounced_take(dir: &std::path::Path) -> (Session, Uuid, PathBuf) {
        let mut session = populated_session_in(dir);
        session.drop_marker(48_000);
        let take_id = session.create_take(0, "Verse".into()).expect("take").id;
        std::fs::create_dir_all(&session.bounces_dir).unwrap();
        let path = session.bounces_dir.join("Verse.mp3");
        std::fs::write(&path, b"mp3").unwrap();
        (session, take_id, path)
    }

    fn bounce_path_of(session: &Session, take_id: Uuid) -> PathBuf {
        session
            .timeline()
            .take(take_id)
            .unwrap()
            .bounce_path
            .clone()
            .unwrap()
    }

    #[test]
    fn rename_to_the_same_filename_keeps_the_bounce_name() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: path.clone(),
                name: "Verse".into(),
            },
        );

        assert!(session.rename_take(take_id, "Verse ".into()));
        assert_eq!(bounce_path_of(&session, take_id), path);

        assert!(session.rename_take(take_id, "VERSE".into()));
        let after = bounce_path_of(&session, take_id);
        assert!(after.exists());
        assert_eq!(after.file_name().unwrap().to_string_lossy(), "VERSE.mp3");
    }

    #[test]
    fn rename_take_moves_finished_bounce() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, old_path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: old_path.clone(),
                name: "Verse".into(),
            },
        );

        assert!(session.rename_take(take_id, "Chorus".into()));

        let new_path = bounce_path_of(&session, take_id);
        assert_eq!(new_path, session.bounces_dir.join("Chorus.mp3"));
        assert!(new_path.exists());
        assert!(!old_path.exists());
    }

    #[test]
    fn rename_during_bounce_moves_file_when_done_lands() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, old_path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Started);

        assert!(session.rename_take(take_id, "Chorus".into()));
        assert!(old_path.exists(), "in-flight bounce must not be touched");

        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: old_path.clone(),
                name: "Verse".into(),
            },
        );

        let new_path = bounce_path_of(&session, take_id);
        assert_eq!(new_path, session.bounces_dir.join("Chorus.mp3"));
        assert!(new_path.exists());
        assert!(!old_path.exists());
    }

    #[test]
    fn done_without_rename_leaves_file_in_place() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: path.clone(),
                name: "Verse".into(),
            },
        );

        assert_eq!(bounce_path_of(&session, take_id), path);
        assert!(path.exists());
    }

    #[test]
    fn merge_deletes_finished_bounce_of_replaced_take() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: path.clone(),
                name: "Verse".into(),
            },
        );
        session.drop_marker(96_000);

        let merged = session
            .merge_segments(1, MergeDirection::Above)
            .and_then(|m| m.merged)
            .expect("merged take");

        assert!(!path.exists(), "stale bounce should be deleted");
        assert_eq!(merged.name, "Verse");
        assert_eq!(merged.end_sample, 96_000);
    }

    #[test]
    fn done_for_merged_away_take_deletes_stale_file() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, path) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Started);
        session.drop_marker(96_000);

        session.merge_segments(1, MergeDirection::Above);
        assert!(path.exists(), "in-flight bounce must not be touched");

        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path: path.clone(),
                name: "Verse".into(),
            },
        );

        assert!(!path.exists(), "stale bounce should be deleted on Done");
        let takes = session.timeline().takes();
        assert_eq!(takes.len(), 1);
        assert_ne!(takes[0].id, take_id);
        assert!(takes[0].bounce_path.is_none());
    }

    /// A stopped session with one take, saved under `dir`.
    fn saved_session_in(dir: &std::path::Path) -> Session {
        let mut session = populated_session_in(dir);
        session.drop_marker(48_000);
        session.create_take(0, "Verse".into()).expect("take");
        session.stop_recording(96_000);
        session
    }

    #[test]
    fn load_restores_saved_state_and_derived_paths() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let saved = saved_session_in(dir.path());

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        assert_eq!(loaded.name, saved.name);
        assert_eq!(loaded.dir(), saved.dir());
        assert_eq!(loaded.bounces_dir, saved.bounces_dir);
        assert_eq!(loaded.end_sample(), Some(96_000));
        assert_eq!(
            loaded.recording_track_paths(),
            saved.recording_track_paths()
        );
        assert_eq!(loaded.timeline().takes()[0].name, "Verse");
        assert!(loaded.is_reopened());
        assert!(!saved.is_reopened());
    }

    fn write_track(path: &Path, frames: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for _ in 0..frames {
            writer.write_sample(0.0f32).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn marker_samples(session: &Session) -> Vec<u64> {
        session
            .timeline()
            .markers()
            .iter()
            .map(|m| m.sample)
            .collect()
    }

    #[test]
    fn interrupted_recording_is_finished_at_the_shortest_track() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = Session::new(SampleRate(48_000), &settings);
        let armed = [
            Channel::fixture(0, Some("Kick"), true),
            Channel::fixture(1, Some("Snare"), true),
        ];
        session.start_recording(&armed).unwrap();
        session.drop_marker(48_000);
        let paths = session.recording_track_paths();
        write_track(&paths[0], 96_000);
        write_track(&paths[1], 90_000);

        session.finish_interrupted_recording();

        assert_eq!(session.end_sample(), Some(90_000));
        assert_eq!(marker_samples(&session), vec![0, 48_000, 90_000]);
        assert_eq!(session.timeline().last_segment(), Some(1));
    }

    #[test]
    fn interrupted_recording_drops_unnamed_markers_past_its_audio() {
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        session.drop_marker(24_000);
        session.drop_marker(48_000);
        write_track(&session.recording_track_paths()[0], 40_000);

        session.finish_interrupted_recording();

        assert_eq!(session.end_sample(), Some(40_000));
        assert_eq!(marker_samples(&session), vec![0, 24_000, 40_000]);
    }

    #[test]
    fn interrupted_recording_keeps_a_take_past_its_audio() {
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        session.drop_marker(24_000);
        session.drop_marker(48_000);
        session.create_take(1, "Outro".into()).unwrap();
        write_track(&session.recording_track_paths()[0], 40_000);

        session.finish_interrupted_recording();

        assert_eq!(session.end_sample(), Some(48_000));
        assert_eq!(marker_samples(&session), vec![0, 24_000, 48_000]);
    }

    #[test]
    fn interrupted_recording_without_readable_tracks_is_left_alone() {
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());

        session.finish_interrupted_recording();

        assert_eq!(session.end_sample(), None);
    }

    #[test]
    fn finished_recording_is_left_alone() {
        let dir = tempdir().unwrap();
        let mut session = saved_session_in(dir.path());
        write_track(&session.recording_track_paths()[0], 200_000);

        session.finish_interrupted_recording();

        assert_eq!(session.end_sample(), Some(96_000));
    }

    #[test]
    fn load_fails_without_a_session_file() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        assert!(Session::load(dir.path(), &settings).is_err());
    }

    #[test]
    fn load_rejects_a_corrupt_session_file() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        std::fs::write(dir.path().join(SESSION_FILE), "not = [valid").unwrap();
        let err = Session::load(dir.path(), &settings).err().expect("error");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn list_is_empty_when_sessions_folder_is_missing() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        assert!(list(&settings).unwrap().is_empty());
    }

    #[test]
    fn list_returns_saved_sessions_newest_first_and_skips_junk() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = saved_session_in(dir.path());
        let original_dir = session.dir().to_path_buf();
        for name in [
            "2026-11-19-195800",
            "2026-12-03-201400",
            "2026-11-26-200200",
        ] {
            session.name = name.into();
            session.dir = settings.sessions_dir.join(name);
            session.persist();
        }
        std::fs::remove_dir_all(original_dir).unwrap();
        std::fs::create_dir_all(settings.sessions_dir.join("not-a-session")).unwrap();

        let names: Vec<_> = list(&settings)
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(
            names,
            [
                "2026-12-03-201400",
                "2026-11-26-200200",
                "2026-11-19-195800"
            ]
        );
    }

    #[test]
    fn done_for_another_sessions_take_leaves_its_file() {
        let dir = tempdir().unwrap();
        let (mut session, _, path) = session_with_bounced_take(dir.path());
        let stranger = Uuid::new_v4();

        session.apply_bounce_event(
            stranger,
            BounceEvent::Done {
                path: path.clone(),
                name: "Verse".into(),
            },
        );

        assert!(path.exists(), "only merged-away takes' files are deleted");
    }

    #[test]
    fn bounces_in_flight_until_done() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, path) = session_with_bounced_take(dir.path());
        assert!(session.has_bounces_in_flight());
        assert_eq!(session.takes_to_rebounce().len(), 1);

        session.apply_bounce_event(take_id, BounceEvent::Started);
        assert!(session.has_bounces_in_flight());

        session.apply_bounce_event(
            take_id,
            BounceEvent::Done {
                path,
                name: "Verse".into(),
            },
        );
        assert!(!session.has_bounces_in_flight());
        assert!(session.takes_to_rebounce().is_empty());
    }

    #[test]
    fn failed_bounce_is_not_in_flight() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, _) = session_with_bounced_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Failed);
        assert!(!session.has_bounces_in_flight());
    }

    #[test]
    fn loaded_session_reports_bounces_left_unfinished() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let saved = saved_session_in(dir.path());

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        let interrupted = loaded.takes_to_rebounce();
        assert_eq!(interrupted.len(), 1);
        assert_eq!(interrupted[0].name, "Verse");
    }
}
