use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bounce::BounceEvent;
use crate::channel::Channel;
use crate::paths;
use crate::session_files::{SESSION_EXTENSION, SessionFiles, find_session_file};
use crate::settings::Settings;
use crate::timeline::{
    BounceStatus, MarkerRefusal, Merge, MergeDirection, SegmentId, Take, Timeline,
};
use crate::track::Track;
use crate::units::SampleRate;

#[derive(Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    /// When the session was started. Sessions saved before this was
    /// kept get it from their name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at: Option<DateTime<Local>>,
    /// The template it was started from, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    /// Where its takes bounce to, fixed when it starts so changing the
    /// setting later doesn't split a session's MP3s across folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounces: Option<PathBuf>,
    #[serde(skip)]
    files: SessionFiles,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_sample: Option<u64>,
    #[serde(flatten)]
    timeline: Timeline,
    #[serde(rename = "track", default)]
    tracks: Vec<Track>,
}

impl Session {
    pub fn new(sample_rate: SampleRate, settings: &Settings) -> Self {
        let now = Local::now();
        let name = now.format(NAME_FORMAT).to_string();
        let files = SessionFiles::new(settings.sessions_dir.join(&name), &name, settings);
        Session {
            name,
            created_at: Some(now),
            template: None,
            bounces: Some(files.bounces().to_path_buf()),
            files,
            tracks: Vec::new(),
            end_sample: None,
            timeline: Timeline::new(sample_rate),
        }
    }

    /// Reads the session saved in `dir`, which is where it was found.
    /// One saved before sessions kept their bounces folder takes the
    /// settings' and saves it straight away, so a later change to the
    /// setting can't move it.
    pub fn load(dir: &Path, settings: &Settings) -> io::Result<Self> {
        let file = find_session_file(dir)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no session file"))?;
        let text = fs::read_to_string(&file)?;
        let mut session: Session =
            toml::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut files = SessionFiles::new(dir.to_path_buf(), &session.name, settings);
        if file.extension().is_some_and(|e| e == SESSION_EXTENSION) {
            files = files.saved_as(file);
        }
        match session
            .bounces
            .clone()
            .or_else(|| session.folder_of_bounces())
        {
            Some(bounces) => session.files = files.bouncing_to(bounces),
            None => session.files = files,
        }
        if session.bounces.is_none() {
            session.bounces = Some(session.files.bounces().to_path_buf());
            session.persist();
        }
        if session.created_at.is_none() {
            session.created_at = created_from_name(&session.name);
        }
        Ok(session)
    }

    /// Where a session saved before it remembered its bounces folder
    /// already put them, so new ones land beside them.
    fn folder_of_bounces(&self) -> Option<PathBuf> {
        self.timeline
            .takes()
            .iter()
            .find_map(|take| take.bounce_path.as_deref()?.parent())
            .map(Path::to_path_buf)
    }

    /// Picks up a session just loaded from disk where the last run left
    /// it: finishes a recording a crash cut off, clears bounces left half
    /// written, and returns the takes whose bounces start over. Only for
    /// a freshly loaded session; on a live one those are still bouncing.
    pub fn recover(&mut self) -> Vec<Take> {
        self.finish_interrupted_recording();
        self.remove_partial_bounces();
        self.takes_to_rebounce()
    }

    /// Takes saved mid-bounce: whatever was bouncing them ended with the
    /// last run.
    fn takes_to_rebounce(&self) -> Vec<Take> {
        self.timeline
            .takes()
            .iter()
            .filter(|t| t.has_bounce_in_flight())
            .cloned()
            .collect()
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    pub fn sample_rate(&self) -> SampleRate {
        self.timeline.sample_rate()
    }

    /// Records the template this session starts from.
    pub fn started_from(mut self, template: Option<&str>) -> Self {
        self.template = template.map(String::from);
        self
    }

    /// Gives the session a new name, moving its folder and file to
    /// match, and its bounces folder too while that's named after it.
    /// A name another session already has gets " 2", " 3" and so on.
    pub fn rename(&mut self, name: &str) -> io::Result<()> {
        let name = name.trim();
        if name == self.name || paths::folder_safe(name).is_empty() {
            return Ok(());
        }
        let bounces_too =
            self.files.bounces().file_name() == Some(OsStr::new(&paths::folder_safe(&self.name)));
        let name = self.free_name(name, bounces_too);
        let mut to = self.files.renamed(&name, bounces_too);
        if self.dir().exists() {
            fs::rename(self.dir(), to.dir())?;
            if let Some(file) = self.files.session_file().file_name() {
                let file = to.dir().join(file);
                if file.exists() && fs::rename(&file, to.session_file()).is_err() {
                    to = to.saved_as(file);
                }
            }
        }
        let from = self.files.bounces();
        if bounces_too && from.exists() && fs::rename(from, to.bounces()).is_err() {
            to = to.bouncing_to(from.to_path_buf());
        }
        self.timeline.move_bounces(from, to.bounces());
        self.created_at = self.created_at.or_else(|| created_from_name(&self.name));
        self.bounces = Some(to.bounces().to_path_buf());
        self.name = name;
        self.files = to;
        self.persist();
        Ok(())
    }

    /// `name`, or the first of "name 2", "name 3" and on whose folders
    /// no other session has.
    fn free_name(&self, name: &str, bounces_too: bool) -> String {
        let free = |path: &Path, own: &Path| !path.exists() || paths::is_same_file(path, own);
        std::iter::once(name.to_string())
            .chain((2..).map(|n| format!("{name} {n}")))
            .find(|name| {
                let to = self.files.renamed(name, bounces_too);
                free(to.dir(), self.dir())
                    && (!bounces_too || free(to.bounces(), self.files.bounces()))
            })
            .expect("some number is free")
    }

    /// Records a template loaded or saved after the session started.
    pub fn set_template(&mut self, template: &str) {
        self.template = Some(template.to_string());
        self.persist();
    }

    pub fn created_at(&self) -> Option<DateTime<Local>> {
        self.created_at
    }

    pub fn template(&self) -> Option<&str> {
        self.template.as_deref()
    }

    pub fn files(&self) -> &SessionFiles {
        &self.files
    }

    pub fn dir(&self) -> &Path {
        self.files.dir()
    }

    pub fn peak_map_path(&self) -> PathBuf {
        self.files.peak_map()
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
        self.tracks().iter().map(|t| self.files.track(t)).collect()
    }

    pub fn last_marker_unbound(&self) -> bool {
        self.timeline.last_marker_unbound()
    }

    pub fn drop_marker(&mut self, sample: u64) {
        self.timeline.mark(sample);
        self.persist();
    }

    pub fn insert_marker(&mut self, sample: u64) -> Result<(), MarkerRefusal> {
        self.timeline.insert_marker(sample)?;
        self.persist();
        Ok(())
    }

    pub fn remove_marker(&mut self, sample: u64) -> Result<(), MarkerRefusal> {
        self.timeline.remove_marker(sample)?;
        self.persist();
        Ok(())
    }

    pub fn delete_last_marker(&mut self) -> bool {
        let deleted = self.timeline.delete_last_marker();
        if deleted {
            self.persist();
        }
        deleted
    }

    pub fn create_take(&mut self, segment: SegmentId, name: String) -> Option<Take> {
        let take = self.timeline.create_take(segment, name)?.clone();
        self.persist();
        Some(take)
    }

    /// Removes the take and deletes its MP3. A bounce still running is
    /// deleted when it arrives, since its take is gone.
    pub fn delete_take(&mut self, take_id: Uuid) -> bool {
        let Some(take) = self.timeline.delete_take(take_id) else {
            return false;
        };
        if let Some(path) = &take.bounce_path {
            let _ = fs::remove_file(path);
        }
        self.persist();
        true
    }

    /// Drops input `index`'s track and moves its recording to the Trash.
    /// Bounces already made keep it in their mix.
    pub fn remove_track(&mut self, index: u16) -> io::Result<()> {
        let Some(at) = self.tracks.iter().position(|t| t.index == index) else {
            return Ok(());
        };
        let file = self.files.track(&self.tracks[at]);
        if file.exists() {
            paths::move_to_trash(&file)?;
        }
        self.tracks.remove(at);
        self.persist();
        Ok(())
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

    /// Merges a segment into its neighbor. Finished bounces of the
    /// replaced takes are deleted; one still running is deleted when it
    /// arrives, since its take is gone.
    pub fn merge_segments(&mut self, source: SegmentId, target: MergeDirection) -> Option<Merge> {
        let merge = self.timeline.merge_segments(source, target)?;
        for path in merge.removed.iter().filter_map(|t| t.bounce_path.as_ref()) {
            let _ = fs::remove_file(path);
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
        let to = self.files.bounce_for(&take.name, Some(from));
        if fs::rename(from, &to).is_ok() {
            self.timeline.set_bounce_path(take_id, to);
        }
    }

    /// Readies takes to bounce again from the tracks as they are now:
    /// every take, or just `only`. Takes still bouncing are left to
    /// finish. Each keeps its MP3 until the new one replaces it.
    pub fn rebounce(&mut self, only: Option<Uuid>) -> Vec<Take> {
        let ids: Vec<Uuid> = self
            .timeline
            .takes()
            .iter()
            .filter(|t| !t.has_bounce_in_flight() && only.is_none_or(|id| id == t.id))
            .map(|t| t.id)
            .collect();
        for &id in &ids {
            self.timeline.set_bounce_status(id, BounceStatus::Pending);
        }
        self.persist();
        ids.iter()
            .filter_map(|&id| self.timeline.take(id).cloned())
            .collect()
    }

    /// Moves a finished bounce from its temporary path to one named after
    /// the take as it is now, so renames during the bounce just work. It
    /// replaces the take's earlier bounce, if it had one. Audio for a
    /// take that no longer exists is deleted.
    fn place_bounce(&mut self, take_id: Uuid, part: &Path) {
        let Some(take) = self.timeline.take(take_id) else {
            let _ = fs::remove_file(part);
            return;
        };
        let earlier = take.bounce_path.clone();
        let to = self.files.bounce_for(&take.name, earlier.as_deref());
        if fs::rename(part, &to).is_ok() {
            if let Some(earlier) = earlier.filter(|earlier| *earlier != to) {
                let _ = fs::remove_file(earlier);
            }
            self.timeline.set_bounce_path(take_id, to);
            self.timeline.set_bounce_status(take_id, BounceStatus::Done);
        } else {
            let _ = fs::remove_file(part);
            self.timeline
                .set_bounce_status(take_id, BounceStatus::Failed);
        }
    }

    pub fn apply_bounce_event(&mut self, take_id: Uuid, event: BounceEvent) {
        match event {
            BounceEvent::Started => {
                self.timeline
                    .set_bounce_status(take_id, BounceStatus::Bouncing);
            }
            BounceEvent::Done { path } => self.place_bounce(take_id, &path),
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
                file: SessionFiles::track_file(c),
            })
            .collect();
        self.tracks = tracks.clone();
        self.end_sample = None;
        self.timeline.mark(0);
        self.persist();
        Some(tracks)
    }

    /// Deletes bounces an earlier run left half written; their takes
    /// bounce again from the start.
    fn remove_partial_bounces(&self) {
        let Ok(entries) = fs::read_dir(self.files.bounces()) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if crate::bounce::is_part(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Finishes a recording that a crash cut off before Stop. The disk
    /// writer flushed every track once a second, so the shortest track
    /// says how far the recording got. Unnamed markers past that are
    /// dropped; one bounding a take is kept, and the recording ends there.
    fn finish_interrupted_recording(&mut self) {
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
        let _ = fs::create_dir_all(self.files.dir());
        let toml = match toml::to_string_pretty(self) {
            Ok(s) => s,
            Err(_) => return,
        };
        let final_path = self.files.session_file();
        let tmp = final_path.with_extension("bhsession.tmp");
        if fs::write(&tmp, &toml).is_ok() && fs::rename(&tmp, final_path).is_ok() {
            // One saved before sessions had their own file moves to it.
            let _ = fs::remove_file(self.files.old_session_file());
        }
    }
}

/// Session folders are named for when they were started.
const NAME_FORMAT: &str = "%Y-%m-%d-%H%M%S";

fn created_from_name(name: &str) -> Option<DateTime<Local>> {
    let naive = NaiveDateTime::parse_from_str(name, NAME_FORMAT).ok()?;
    naive.and_local_timezone(Local).earliest()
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
    sessions.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.name.cmp(&a.name))
    });
    Ok(sessions)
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
        assert_eq!(session.dir(), settings.sessions_dir.join(&session.name));
        assert_eq!(
            session.files().bounces(),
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
        assert_eq!(recorded[0].file, PathBuf::from("tracks/ch01-Kick.wav"));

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

    fn read_session_toml(session: &Session) -> String {
        std::fs::read_to_string(session.files().session_file()).expect("read the session file")
    }

    fn populated_session_in(dir: &std::path::Path) -> Session {
        let settings = settings_in(dir);
        let mut session = Session::new(SampleRate(48_000), &settings);
        let armed = vec![Channel::fixture(0, Some("Kick"), true)];
        session.start_recording(&armed).expect("non-empty");
        session
    }

    #[test]
    fn a_removed_track_is_gone_from_the_saved_session() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = Session::new(SampleRate(48_000), &settings);
        let armed = vec![
            Channel::fixture(0, Some("Kick"), true),
            Channel::fixture(3, Some("Snare"), true),
        ];
        session.start_recording(&armed).expect("non-empty");
        session.stop_recording(96_000);

        session.remove_track(0).unwrap();

        let loaded = Session::load(session.dir(), &settings).expect("load");
        let left: Vec<u16> = loaded.tracks().iter().map(|t| t.index).collect();
        assert_eq!(left, [3]);
    }

    #[test]
    fn persist_no_op_when_dir_missing() {
        // Pre-recording state: dir doesn't exist yet, persist must not panic.
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = Session::new(SampleRate(48_000), &settings);
        // Trigger a path that calls persist (no dir yet).
        session.stop_recording(0);
        assert!(!session.files().session_file().exists());
    }

    #[test]
    fn persist_roundtrips_through_toml() {
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        session.drop_marker(48_000);
        session
            .create_take(
                session.timeline().segment_id(0).unwrap(),
                "Verse".to_string(),
            )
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
        // state must rewrite the session file. New mutations need to be
        // added here or this test fails. We delete the file before each
        // call to prove the call itself recreates it (rather than
        // comparing content, which can revert across mutation pairs).
        let dir = tempdir().unwrap();
        let mut session = populated_session_in(dir.path());
        let toml = session.files().session_file().to_path_buf();
        assert!(toml.exists(), "start_recording should write");

        std::fs::remove_file(&toml).unwrap();
        session.drop_marker(48_000);
        assert!(toml.exists(), "drop_marker should write");

        std::fs::remove_file(&toml).unwrap();
        session
            .create_take(session.timeline().segment_id(0).unwrap(), "Verse".into())
            .expect("take");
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
            },
        );
        assert!(toml.exists(), "apply_bounce_event(Done) should write");

        std::fs::remove_file(&toml).unwrap();
        session.rename_take(take_id, "Chorus".into());
        assert!(toml.exists(), "rename_take should write");

        session.drop_marker(60_000);
        std::fs::remove_file(&toml).unwrap();
        session.merge_segments(
            session.timeline().segment_id(1).unwrap(),
            MergeDirection::Above,
        );
        assert!(toml.exists(), "merge_segments should write");

        // Need an unbound marker before delete_last_marker can act.
        session.drop_marker(72_000);
        std::fs::remove_file(&toml).unwrap();
        session.delete_last_marker();
        assert!(toml.exists(), "delete_last_marker should write");

        std::fs::remove_file(&toml).unwrap();
        session.stop_recording(96_000);
        assert!(toml.exists(), "stop_recording should write");

        let remaining = session.timeline().takes()[0].id;
        std::fs::remove_file(&toml).unwrap();
        session.delete_take(remaining);
        assert!(toml.exists(), "delete_take should write");
    }

    /// A recording with one "Verse" take, and the MP3 its bounce has
    /// just written to the temporary path.
    fn session_with_bouncing_take(dir: &std::path::Path) -> (Session, Uuid, PathBuf) {
        let mut session = populated_session_in(dir);
        session.drop_marker(48_000);
        let take_id = session
            .create_take(session.timeline().segment_id(0).unwrap(), "Verse".into())
            .expect("take")
            .id;
        std::fs::create_dir_all(session.files().bounces()).unwrap();
        let part = crate::bounce::part_path(session.files().bounces(), take_id);
        std::fs::write(&part, b"mp3").unwrap();
        (session, take_id, part)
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

    fn done(path: &Path) -> BounceEvent {
        BounceEvent::Done {
            path: path.to_path_buf(),
        }
    }

    #[test]
    fn done_moves_bounce_to_the_take_name() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());

        session.apply_bounce_event(take_id, done(&part));

        let path = bounce_path_of(&session, take_id);
        assert_eq!(path, session.files().bounces().join("Verse.mp3"));
        assert!(path.exists());
        assert!(!part.exists());
        let take = session.timeline().take(take_id).unwrap();
        assert_eq!(take.bounce_status, BounceStatus::Done);
    }

    #[test]
    fn done_never_overwrites_another_bounce() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        let existing = session.files().bounces().join("Verse.mp3");
        std::fs::write(&existing, b"other").unwrap();

        session.apply_bounce_event(take_id, done(&part));

        assert_eq!(
            bounce_path_of(&session, take_id),
            session.files().bounces().join("Verse-2.mp3")
        );
        assert_eq!(std::fs::read(&existing).unwrap(), b"other");
    }

    #[test]
    fn rename_to_the_same_filename_keeps_the_bounce_name() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let before = bounce_path_of(&session, take_id);

        assert!(session.rename_take(take_id, "Verse ".into()));
        assert_eq!(bounce_path_of(&session, take_id), before);

        assert!(session.rename_take(take_id, "VERSE".into()));
        let after = bounce_path_of(&session, take_id);
        assert!(after.exists());
        assert_eq!(after.file_name().unwrap().to_string_lossy(), "VERSE.mp3");
    }

    #[test]
    fn rename_take_moves_finished_bounce() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let old_path = bounce_path_of(&session, take_id);

        assert!(session.rename_take(take_id, "Chorus".into()));

        let new_path = bounce_path_of(&session, take_id);
        assert_eq!(new_path, session.files().bounces().join("Chorus.mp3"));
        assert!(new_path.exists());
        assert!(!old_path.exists());
    }

    #[test]
    fn rename_during_bounce_names_the_file_when_done_lands() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Started);

        assert!(session.rename_take(take_id, "Chorus".into()));
        session.apply_bounce_event(take_id, done(&part));

        let path = bounce_path_of(&session, take_id);
        assert_eq!(path, session.files().bounces().join("Chorus.mp3"));
        assert!(path.exists());
        assert!(!session.files().bounces().join("Verse.mp3").exists());
    }

    #[test]
    fn a_rebounce_replaces_the_earlier_bounce() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let earlier = bounce_path_of(&session, take_id);

        let again = session.rebounce(None);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].bounce_status, BounceStatus::Pending);
        assert!(earlier.exists(), "kept until the new bounce lands");
        std::fs::write(&part, b"new").unwrap();
        session.apply_bounce_event(take_id, done(&part));

        assert_eq!(bounce_path_of(&session, take_id), earlier);
        assert_eq!(std::fs::read(&earlier).unwrap(), b"new");
    }

    #[test]
    fn a_take_renamed_while_rebouncing_leaves_no_old_bounce_behind() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let earlier = bounce_path_of(&session, take_id);

        session.rebounce(Some(take_id));
        assert!(session.rename_take(take_id, "Chorus".into()));
        std::fs::write(&part, b"new").unwrap();
        session.apply_bounce_event(take_id, done(&part));

        assert!(!earlier.exists());
        assert_eq!(
            bounce_path_of(&session, take_id),
            session.files().bounces().join("Chorus.mp3")
        );
    }

    #[test]
    fn a_take_still_bouncing_isnt_bounced_twice() {
        let dir = tempdir().unwrap();
        let (mut session, _, _) = session_with_bouncing_take(dir.path());
        assert!(session.rebounce(None).is_empty());
    }

    #[test]
    fn merge_deletes_finished_bounce_of_replaced_take() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let path = bounce_path_of(&session, take_id);
        session.drop_marker(96_000);

        let merged = session
            .merge_segments(
                session.timeline().segment_id(1).unwrap(),
                MergeDirection::Above,
            )
            .and_then(|m| m.merged)
            .expect("merged take");

        assert!(!path.exists(), "stale bounce should be deleted");
        assert_eq!(merged.name, "Verse");
        assert_eq!(merged.end_sample, 96_000);
    }

    #[test]
    fn delete_take_unnames_the_segment_and_deletes_its_mp3() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, done(&part));
        let path = bounce_path_of(&session, take_id);
        let markers = session.timeline().markers().len();

        assert!(session.delete_take(take_id));

        assert!(session.timeline().takes().is_empty());
        assert_eq!(session.timeline().markers().len(), markers);
        assert!(!path.exists(), "its MP3 should be deleted");
        assert!(!session.delete_take(take_id));
    }

    #[test]
    fn done_for_merged_away_take_deletes_stale_file() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Started);
        session.drop_marker(96_000);
        session.merge_segments(
            session.timeline().segment_id(1).unwrap(),
            MergeDirection::Above,
        );

        session.apply_bounce_event(take_id, done(&part));

        assert!(!part.exists(), "stale bounce should be deleted on Done");
        assert!(!session.files().bounces().join("Verse.mp3").exists());
        let takes = session.timeline().takes();
        assert_eq!(takes.len(), 1);
        assert_ne!(takes[0].id, take_id);
        assert!(takes[0].bounce_path.is_none());
    }

    /// A stopped session with one take, saved under `dir`.
    fn saved_session_in(dir: &std::path::Path) -> Session {
        let mut session = populated_session_in(dir);
        session.drop_marker(48_000);
        session
            .create_take(session.timeline().segment_id(0).unwrap(), "Verse".into())
            .expect("take");
        session.stop_recording(96_000);
        session
    }

    /// A saved session whose take "Verse" bounced into its bounces
    /// folder.
    fn bounced_session_in(dir: &std::path::Path) -> Session {
        let mut session = saved_session_in(dir);
        let take_id = session.timeline().takes()[0].id;
        let part = session.files().bounces().join("Verse.part");
        std::fs::create_dir_all(session.files().bounces()).unwrap();
        std::fs::write(&part, "mp3").unwrap();
        session.apply_bounce_event(take_id, BounceEvent::Started);
        session.apply_bounce_event(take_id, BounceEvent::Done { path: part });
        session
    }

    #[test]
    fn a_renamed_session_moves_its_folder_file_and_bounces() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = bounced_session_in(dir.path());
        let started = session.created_at();

        session.rename("  Friday: the good one ").unwrap();

        let folder = settings.sessions_dir.join("Friday- the good one");
        let bounce = settings.bounces_dir.join("Friday- the good one/Verse.mp3");
        assert!(folder.join("Friday- the good one.bhsession").is_file());
        assert!(bounce.is_file());
        let loaded = Session::load(&folder, &settings).expect("load");
        assert_eq!(loaded.name, "Friday: the good one");
        assert_eq!(loaded.created_at(), started);
        assert_eq!(loaded.tracks().len(), 1);
        assert_eq!(
            loaded.timeline().takes()[0].bounce_path.as_deref(),
            Some(bounce.as_path())
        );
        assert_eq!(
            std::fs::read_dir(&settings.sessions_dir).unwrap().count(),
            1
        );
    }

    #[test]
    fn a_name_another_session_has_gets_a_number() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        std::fs::create_dir_all(settings.sessions_dir.join("Practice")).unwrap();
        std::fs::create_dir_all(settings.bounces_dir.join("Practice 2")).unwrap();
        let mut session = saved_session_in(dir.path());

        session.rename("Practice").unwrap();

        assert_eq!(session.name, "Practice 3");
        assert_eq!(session.dir(), settings.sessions_dir.join("Practice 3"));
    }

    #[test]
    fn a_session_named_before_recording_records_into_that_folder() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = Session::new(SampleRate(48_000), &settings);

        session.rename("Rehearsal").unwrap();
        assert!(!settings.sessions_dir.exists());
        session
            .start_recording(&[Channel::fixture(0, Some("Kick"), true)])
            .expect("armed");

        assert!(
            settings
                .sessions_dir
                .join("Rehearsal/Rehearsal.bhsession")
                .is_file()
        );
        assert_eq!(
            session.files().bounces(),
            settings.bounces_dir.join("Rehearsal")
        );
    }

    #[test]
    fn bounces_kept_somewhere_else_stay_put() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = bounced_session_in(dir.path());
        let elsewhere = dir.path().join("mixes");
        std::fs::rename(session.files().bounces(), &elsewhere).unwrap();
        session.files = session.files.clone().bouncing_to(elsewhere.clone());
        session
            .timeline
            .move_bounces(&settings.bounces_dir.join(&session.name), &elsewhere);

        session.rename("Gig").unwrap();

        assert_eq!(session.files().bounces(), elsewhere);
        assert!(elsewhere.join("Verse.mp3").is_file());
    }

    #[test]
    fn load_restores_saved_state_and_derived_paths() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let saved = saved_session_in(dir.path());

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        assert_eq!(loaded.name, saved.name);
        assert_eq!(loaded.dir(), saved.dir());
        assert_eq!(loaded.files(), saved.files());
        assert_eq!(loaded.end_sample(), Some(96_000));
        assert_eq!(
            loaded.recording_track_paths(),
            saved.recording_track_paths()
        );
        assert_eq!(loaded.timeline().takes()[0].name, "Verse");
    }

    #[test]
    fn a_session_keeps_its_bounces_folder_when_the_setting_changes() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let saved = saved_session_in(dir.path());
        let moved = Settings {
            bounces_dir: dir.path().join("elsewhere"),
            ..settings.clone()
        };

        let loaded = Session::load(saved.dir(), &moved).expect("load");

        assert_eq!(loaded.files().bounces(), saved.files().bounces());
    }

    #[test]
    fn an_older_session_keeps_bouncing_beside_its_earlier_bounces() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut saved = saved_session_in(dir.path());
        let take_id = saved.timeline().takes()[0].id;
        let earlier = dir.path().join("before").join(&saved.name);
        saved
            .timeline
            .set_bounce_path(take_id, earlier.join("Verse.mp3"));
        saved.bounces = None;
        saved.persist();

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        assert_eq!(loaded.files().bounces(), earlier);
        let reloaded = Session::load(saved.dir(), &settings).expect("load");
        assert_eq!(reloaded.files().bounces(), earlier);
    }

    #[test]
    fn an_older_session_bounces_to_the_setting_and_then_keeps_it() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut saved = saved_session_in(dir.path());
        saved.bounces = None;
        saved.persist();

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        let expected = settings.bounces_dir.join(&saved.name);
        assert_eq!(loaded.files().bounces(), expected);
        let moved = Settings {
            bounces_dir: dir.path().join("elsewhere"),
            ..settings.clone()
        };
        let reloaded = Session::load(saved.dir(), &moved).expect("load");
        assert_eq!(reloaded.files().bounces(), expected);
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
        session
            .create_take(session.timeline().segment_id(1).unwrap(), "Outro".into())
            .unwrap();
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
    fn when_and_from_what_it_started_survive_a_save() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut saved = populated_session_in(dir.path()).started_from(Some("Full band"));
        saved.stop_recording(48_000);

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        assert_eq!(loaded.template(), Some("Full band"));
        assert_eq!(loaded.created_at(), saved.created_at());
    }

    #[test]
    fn older_sessions_are_dated_by_their_name() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let saved = saved_session_in(dir.path());
        let file = saved.files().session_file().to_path_buf();
        let text = std::fs::read_to_string(&file).unwrap();
        let older: String = text
            .lines()
            .filter(|l| !l.starts_with("created_at"))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(&file, older).unwrap();

        let loaded = Session::load(saved.dir(), &settings).expect("load");

        let expected = created_from_name(&saved.name).expect("timestamp name");
        assert_eq!(loaded.created_at(), Some(expected));
    }

    #[test]
    fn a_session_saved_before_its_own_file_type_moves_to_one() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut saved = saved_session_in(dir.path());
        let old = saved.dir().join("session.toml");
        std::fs::rename(saved.files().session_file(), &old).unwrap();

        let mut loaded = Session::load(saved.dir(), &settings).expect("load");
        assert_eq!(loaded.timeline().takes()[0].name, "Verse");
        loaded.drop_marker(72_000);

        assert!(!old.exists());
        assert!(saved.files().session_file().exists());
        saved = Session::load(saved.dir(), &settings).expect("reload");
        assert_eq!(
            saved.timeline().markers().len(),
            loaded.timeline().markers().len()
        );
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
        std::fs::write(dir.path().join("s.bhsession"), "not = [valid").unwrap();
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
            session.files = SessionFiles::new(settings.sessions_dir.join(name), name, &settings);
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
    fn list_orders_by_when_sessions_started_not_their_names() {
        let dir = tempdir().unwrap();
        let settings = settings_in(dir.path());
        let mut session = saved_session_in(dir.path());
        let original_dir = session.dir().to_path_buf();
        for (name, started) in [
            ("b-later-name", "2026-11-01"),
            ("a-earlier-name", "2026-12-01"),
        ] {
            session.name = name.into();
            session.created_at = chrono::NaiveDate::parse_from_str(started, "%Y-%m-%d")
                .unwrap()
                .and_hms_opt(20, 0, 0)
                .unwrap()
                .and_local_timezone(Local)
                .earliest();
            session.files = SessionFiles::new(settings.sessions_dir.join(name), name, &settings);
            session.persist();
        }
        std::fs::remove_dir_all(original_dir).unwrap();

        let names: Vec<_> = list(&settings)
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["a-earlier-name", "b-later-name"]);
    }

    #[test]
    fn done_for_an_unknown_take_deletes_its_temporary_file() {
        let dir = tempdir().unwrap();
        let (mut session, _, part) = session_with_bouncing_take(dir.path());

        session.apply_bounce_event(Uuid::new_v4(), done(&part));

        assert!(!part.exists());
    }

    #[test]
    fn takes_bouncing_need_a_rebounce_until_done() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, part) = session_with_bouncing_take(dir.path());
        assert_eq!(session.takes_to_rebounce().len(), 1);

        session.apply_bounce_event(take_id, BounceEvent::Started);
        assert_eq!(session.takes_to_rebounce().len(), 1);

        session.apply_bounce_event(take_id, done(&part));
        assert!(session.takes_to_rebounce().is_empty());
    }

    #[test]
    fn partial_bounces_are_removed_and_finished_ones_kept() {
        let dir = tempdir().unwrap();
        let (session, _, part) = session_with_bouncing_take(dir.path());
        let bounces = session.files().bounces();
        let hidden = bounces.join(".0b0e6c1e-0000-0000-0000-000000000000.mp3.part");
        let finished = bounces.join("Chorus.mp3");
        std::fs::write(&hidden, b"mp3").unwrap();
        std::fs::write(&finished, b"mp3").unwrap();

        session.remove_partial_bounces();

        assert!(!part.exists());
        assert!(!hidden.exists());
        assert!(finished.exists());
    }

    #[test]
    fn a_failed_bounce_isnt_redone_on_open() {
        let dir = tempdir().unwrap();
        let (mut session, take_id, _) = session_with_bouncing_take(dir.path());
        session.apply_bounce_event(take_id, BounceEvent::Failed);
        assert!(session.takes_to_rebounce().is_empty());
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
