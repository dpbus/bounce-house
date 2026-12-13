use std::collections::HashMap;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::audio::Durable;
use crate::bounce::{BounceEvent, BounceJob, BouncePool};
use crate::session::Session;
use crate::timeline::Take;

/// Runs bounces and gets each result back to the session it's for,
/// even one the user has since left.
pub struct Bouncer {
    pool: BouncePool,
    pending: PendingBounces,
    /// Sessions left (Ctrl+N, Ctrl+O) with bounces still running, kept
    /// until those finish so the results are saved.
    parked: Vec<Session>,
}

impl Bouncer {
    pub fn start() -> Self {
        Bouncer {
            pool: BouncePool::start(),
            pending: PendingBounces::default(),
            parked: Vec::new(),
        }
    }

    /// Bounces `take` from `session`'s tracks. `durable` is the live
    /// writer's progress while the recording is still being written.
    pub fn submit(&mut self, session: &Session, take: Take, durable: Option<Durable>) {
        self.pending.add(take.id, session.dir());
        self.pool.dispatch(BounceJob {
            take,
            sample_rate: session.sample_rate(),
            bounces_dir: session.files().bounces().to_path_buf(),
            track_files: session.recording_track_paths(),
            durable,
        });
    }

    /// The take was merged away: its bounce is thrown away on arrival.
    pub fn discard(&mut self, take_id: Uuid) {
        self.pending.discard(take_id);
    }

    /// Bounces whose result someone is still waiting for.
    pub fn in_flight(&self) -> usize {
        self.pending.in_flight()
    }

    /// Whether any of the session in `dir`'s takes are still bouncing.
    pub fn is_busy(&self, dir: &Path) -> bool {
        self.pending.is_busy(dir)
    }

    /// Keeps `session` until its bounces finish; drops it if none are
    /// running.
    pub fn park(&mut self, session: Session) {
        if self.pending.is_busy(session.dir()) {
            self.parked.push(session);
        }
    }

    /// Takes back the parked session saved in `dir`, if there is one.
    pub fn unpark(&mut self, dir: &Path) -> Option<Session> {
        let i = self.parked.iter().position(|s| s.dir() == dir)?;
        Some(self.parked.swap_remove(i))
    }

    /// Applies finished work to `current` or to the parked session it
    /// belongs to.
    pub fn deliver(&mut self, mut current: Option<&mut Session>) {
        for update in self.pool.drain_updates() {
            let bounce = self
                .pending
                .settle(update.take_id, &update.event)
                .filter(|b| !b.discard);
            let owner = bounce.and_then(|bounce| {
                current
                    .as_deref_mut()
                    .into_iter()
                    .chain(&mut self.parked)
                    .find(|s| s.dir() == bounce.session_dir)
            });
            match (owner, update.event) {
                (Some(session), event) => session.apply_bounce_event(update.take_id, event),
                (None, BounceEvent::Done { path }) => {
                    let _ = std::fs::remove_file(path);
                }
                _ => {}
            }
        }
        let pending = &self.pending;
        self.parked.retain(|s| pending.is_busy(s.dir()));
    }
}

/// One per bounce sent off, until it finishes.
#[derive(Clone, Debug, PartialEq)]
struct PendingBounce {
    session_dir: PathBuf,
    discard: bool,
}

#[derive(Default)]
struct PendingBounces(HashMap<Uuid, PendingBounce>);

impl PendingBounces {
    fn add(&mut self, take_id: Uuid, session_dir: &Path) {
        let bounce = PendingBounce {
            session_dir: session_dir.to_path_buf(),
            discard: false,
        };
        self.0.insert(take_id, bounce);
    }

    fn discard(&mut self, take_id: Uuid) {
        if let Some(bounce) = self.0.get_mut(&take_id) {
            bounce.discard = true;
        }
    }

    /// The pending bounce `event` is for, removed once it's over.
    /// `None` for work nobody asked for.
    fn settle(&mut self, take_id: Uuid, event: &BounceEvent) -> Option<PendingBounce> {
        match event {
            BounceEvent::Started => self.0.get(&take_id).cloned(),
            BounceEvent::Done { .. } | BounceEvent::Failed => self.0.remove(&take_id),
        }
    }

    fn in_flight(&self) -> usize {
        self.0.values().filter(|b| !b.discard).count()
    }

    fn is_busy(&self, session_dir: &Path) -> bool {
        self.0.values().any(|t| t.session_dir == session_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done() -> BounceEvent {
        BounceEvent::Done {
            path: PathBuf::from("x.mp3"),
        }
    }

    #[test]
    fn a_bounce_is_pending_until_it_ends() {
        let mut pending = PendingBounces::default();
        let id = Uuid::new_v4();
        pending.add(id, Path::new("/s/a"));
        assert_eq!(pending.in_flight(), 1);

        assert!(pending.settle(id, &BounceEvent::Started).is_some());
        assert_eq!(pending.in_flight(), 1);

        let bounce = pending.settle(id, &done()).expect("bounce");
        assert_eq!(bounce.session_dir, Path::new("/s/a"));
        assert_eq!(pending.in_flight(), 0);
        assert!(!pending.is_busy(Path::new("/s/a")));
    }

    #[test]
    fn a_failed_bounce_is_no_longer_pending() {
        let mut pending = PendingBounces::default();
        let id = Uuid::new_v4();
        pending.add(id, Path::new("/s/a"));
        assert!(pending.settle(id, &BounceEvent::Failed).is_some());
        assert!(!pending.is_busy(Path::new("/s/a")));
    }

    #[test]
    fn a_discarded_bounce_keeps_its_session_busy_but_isnt_waited_for() {
        let mut pending = PendingBounces::default();
        let id = Uuid::new_v4();
        pending.add(id, Path::new("/s/a"));
        pending.discard(id);

        assert_eq!(pending.in_flight(), 0);
        assert!(pending.is_busy(Path::new("/s/a")));
        assert!(pending.settle(id, &done()).expect("bounce").discard);
        assert!(!pending.is_busy(Path::new("/s/a")));
    }

    #[test]
    fn work_nobody_asked_for_isnt_pending() {
        let mut pending = PendingBounces::default();
        assert!(pending.settle(Uuid::new_v4(), &done()).is_none());
    }

    #[test]
    fn pending_bounces_tell_sessions_apart() {
        let mut pending = PendingBounces::default();
        pending.add(Uuid::new_v4(), Path::new("/s/a"));
        assert!(pending.is_busy(Path::new("/s/a")));
        assert!(!pending.is_busy(Path::new("/s/b")));
    }
}
