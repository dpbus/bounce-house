use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::units::SampleRate;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub sample: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BounceStatus {
    Pending,
    Bouncing,
    Done,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Take {
    pub id: Uuid,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
    pub color_index: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounce_path: Option<PathBuf>,
    pub bounce_status: BounceStatus,
}

/// Marker/take structure laid down against a recording, in
/// recording-relative samples. Owns the sample rate and answers all
/// time-domain questions about the session's events.
#[derive(Serialize, Deserialize)]
pub struct Timeline {
    sample_rate: SampleRate,
    #[serde(rename = "marker", default)]
    markers: Vec<Marker>,
    #[serde(rename = "take", default)]
    takes: Vec<Take>,
}

impl Timeline {
    pub fn new(sample_rate: SampleRate) -> Self {
        Self {
            sample_rate,
            markers: Vec::new(),
            takes: Vec::new(),
        }
    }

    pub fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub fn markers(&self) -> &[Marker] {
        &self.markers
    }

    pub fn takes(&self) -> &[Take] {
        &self.takes
    }

    pub fn secs_at(&self, sample: u64) -> u64 {
        sample / (self.sample_rate.0 as u64).max(1)
    }

    pub fn duration_secs(&self, start_sample: u64, end_sample: u64) -> u64 {
        self.secs_at(end_sample.saturating_sub(start_sample))
    }

    pub fn since_last_marker_secs(&self, current_rel_sample: u64) -> u64 {
        let last = self.markers.last().map(|m| m.sample).unwrap_or(0);
        self.secs_at(current_rel_sample.saturating_sub(last))
    }

    pub fn next_take_color(&self) -> u8 {
        self.takes.len() as u8
    }

    /// Spans between consecutive markers, oldest first.
    pub fn segments(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.markers.windows(2).map(|w| (w[0].sample, w[1].sample))
    }

    /// Ignored unless it falls after the last marker, so no segment is
    /// ever empty.
    pub fn mark(&mut self, sample: u64) {
        if self.markers.last().is_some_and(|m| m.sample >= sample) {
            return;
        }
        self.markers.push(Marker { sample });
    }

    /// Whether the last marker exists and isn't part of any take. Shared
    /// precondition for delete and retroactive name — both act on the
    /// literal last marker.
    pub fn last_marker_unbound(&self) -> bool {
        if self.markers.len() <= 1 {
            return false;
        }
        let last = self.markers.last().unwrap();
        !self
            .takes
            .iter()
            .any(|t| t.start_sample == last.sample || t.end_sample == last.sample)
    }

    pub fn delete_last_marker(&mut self) -> bool {
        if !self.last_marker_unbound() {
            return false;
        }
        self.markers.pop();
        true
    }

    /// Name the most recent segment.
    pub fn create_take(&mut self, name: String) -> Option<&Take> {
        let last = self.markers.len().checked_sub(2)?;
        self.create_take_at(last, name)
    }

    /// Name the segment at `index`. Returns `None` if the segment
    /// doesn't exist or is already a take.
    pub fn create_take_at(&mut self, index: usize, name: String) -> Option<&Take> {
        let (start_sample, end_sample) = self.segments().nth(index)?;
        if self.takes.iter().any(|t| t.start_sample == start_sample) {
            return None;
        }
        let take = Take {
            id: Uuid::new_v4(),
            name,
            start_sample,
            end_sample,
            color_index: self.next_take_color(),
            bounce_path: None,
            bounce_status: BounceStatus::Pending,
        };
        let at = self
            .takes
            .partition_point(|t| t.start_sample < start_sample);
        self.takes.insert(at, take);
        Some(&self.takes[at])
    }

    pub fn take(&self, take_id: Uuid) -> Option<&Take> {
        self.takes.iter().find(|t| t.id == take_id)
    }

    /// Returns false if the take doesn't exist or already has `name`.
    pub fn rename_take(&mut self, take_id: Uuid, name: String) -> bool {
        match self.takes.iter_mut().find(|t| t.id == take_id) {
            Some(take) if take.name != name => {
                take.name = name;
                true
            }
            _ => false,
        }
    }

    pub fn set_bounce_status(&mut self, take_id: Uuid, status: BounceStatus) -> bool {
        if let Some(take) = self.takes.iter_mut().find(|t| t.id == take_id) {
            take.bounce_status = status;
            true
        } else {
            false
        }
    }

    pub fn set_bounce_path(&mut self, take_id: Uuid, path: PathBuf) -> bool {
        if let Some(take) = self.takes.iter_mut().find(|t| t.id == take_id) {
            take.bounce_path = Some(path);
            true
        } else {
            false
        }
    }

    /// Color for a marker at `sample` — the bounding take's color if any.
    /// Prefers the take that ends here over one that starts here.
    pub fn marker_color_index(&self, sample: u64) -> Option<u8> {
        self.takes
            .iter()
            .find(|t| t.end_sample == sample)
            .or_else(|| self.takes.iter().find(|t| t.start_sample == sample))
            .map(|t| t.color_index)
    }

    pub fn is_marker_bound(&self, sample: u64) -> bool {
        self.marker_color_index(sample).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline() -> Timeline {
        Timeline::new(SampleRate(48_000))
    }

    #[test]
    fn new_starts_empty() {
        let t = timeline();
        assert!(t.markers().is_empty());
        assert!(t.takes().is_empty());
        assert_eq!(t.next_take_color(), 0);
    }

    #[test]
    fn mark_appends_in_order() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        let samples: Vec<u64> = t.markers().iter().map(|m| m.sample).collect();
        assert_eq!(samples, vec![0, 48_000, 96_000]);
    }

    #[test]
    fn last_marker_unbound_needs_at_least_two_markers() {
        let mut t = timeline();
        t.mark(0);
        // Single marker — not unbound (no preceding marker to span from).
        assert!(!t.last_marker_unbound());
        t.mark(48_000);
        assert!(t.last_marker_unbound());
    }

    #[test]
    fn last_marker_unbound_false_after_take_consumes_it() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("v1".into());
        // Take consumed the trailing marker as its end.
        assert!(!t.last_marker_unbound());
    }

    #[test]
    fn delete_last_marker_only_removes_unbound() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(t.delete_last_marker());
        assert_eq!(t.markers().len(), 1);

        t.mark(96_000);
        t.create_take("v1".into());
        // Last marker is now bound to a take — refuse delete.
        assert!(!t.delete_last_marker());
        assert_eq!(t.markers().len(), 2);
    }

    #[test]
    fn create_take_uses_last_two_markers() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        assert!(t.create_take("verse".into()).is_some());
        let take = &t.takes()[0];
        assert_eq!(take.start_sample, 48_000);
        assert_eq!(take.end_sample, 96_000);
        assert_eq!(take.name, "verse");
    }

    #[test]
    fn create_take_rejects_when_last_marker_bound() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(t.create_take("first".into()).is_some());
        // Now the last marker is bound; another create_take should fail
        // until a new marker is dropped.
        assert!(t.create_take("second".into()).is_none());
    }

    #[test]
    fn create_take_assigns_unique_ids_and_advancing_colors() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("a".into());
        t.mark(96_000);
        t.create_take("b".into());

        let takes = t.takes();
        assert_ne!(takes[0].id, takes[1].id);
        assert_eq!(takes[0].color_index, 0);
        assert_eq!(takes[1].color_index, 1);
        assert_eq!(t.next_take_color(), 2);
    }

    #[test]
    fn segments_pair_consecutive_markers() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        let segments: Vec<_> = t.segments().collect();
        assert_eq!(segments, vec![(0, 48_000), (48_000, 96_000)]);
    }

    #[test]
    fn segments_empty_with_fewer_than_two_markers() {
        let mut t = timeline();
        assert_eq!(t.segments().count(), 0);
        t.mark(0);
        assert_eq!(t.segments().count(), 0);
    }

    #[test]
    fn create_take_at_names_earlier_segment_after_later_markers() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        t.mark(144_000);

        let take = t.create_take_at(0, "intro".into()).unwrap();
        assert_eq!((take.start_sample, take.end_sample), (0, 48_000));
        assert_eq!(take.name, "intro");
    }

    #[test]
    fn mark_at_or_before_the_last_marker_is_ignored() {
        let mut t = timeline();
        t.mark(0);
        t.mark(0);
        t.mark(48_000);
        t.mark(48_000);
        t.mark(24_000);
        let samples: Vec<u64> = t.markers().iter().map(|m| m.sample).collect();
        assert_eq!(samples, vec![0, 48_000]);
    }

    #[test]
    fn create_take_at_rejects_already_named_segment() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(t.create_take_at(0, "first".into()).is_some());
        assert!(t.create_take_at(0, "again".into()).is_none());
        assert_eq!(t.takes().len(), 1);
    }

    #[test]
    fn create_take_at_rejects_out_of_range_index() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(t.create_take_at(1, "nope".into()).is_none());
    }

    #[test]
    fn create_take_at_keeps_takes_sorted_by_start() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        t.mark(144_000);

        t.create_take_at(2, "c".into());
        t.create_take_at(0, "a".into());
        t.create_take_at(1, "b".into());

        let names: Vec<_> = t.takes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b", "c"]);
    }

    #[test]
    fn rename_take_updates_name() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        let id = t.create_take("v1".into()).unwrap().id;

        assert!(t.rename_take(id, "Chorus".into()));
        assert_eq!(t.take(id).unwrap().name, "Chorus");
    }

    #[test]
    fn rename_take_rejects_unknown_id_and_unchanged_name() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        let id = t.create_take("v1".into()).unwrap().id;

        assert!(!t.rename_take(Uuid::new_v4(), "x".into()));
        assert!(!t.rename_take(id, "v1".into()));
    }

    #[test]
    fn create_take_at_gives_out_of_order_takes_distinct_colors() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);

        t.create_take_at(1, "later".into());
        t.create_take_at(0, "earlier".into());

        let colors: Vec<_> = t.takes().iter().map(|t| t.color_index).collect();
        assert_eq!(colors, vec![1, 0]);
    }

    #[test]
    fn marker_color_index_finds_take_at_endpoint() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("v1".into());

        // Sample at end of take returns its color.
        assert_eq!(t.marker_color_index(48_000), Some(0));
        assert_eq!(t.marker_color_index(0), Some(0));
        // Random sample — not bound.
        assert_eq!(t.marker_color_index(12345), None);
    }

    #[test]
    fn marker_color_index_prefers_end_over_start() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000); // end of take 0
        t.create_take("a".into());
        // Add another take that starts where the previous ended.
        t.mark(96_000);
        t.create_take("b".into());
        // Sample 48_000 is BOTH end of take 0 AND start of take 1.
        // Should prefer the end (take 0 → color 0).
        assert_eq!(t.marker_color_index(48_000), Some(0));
    }

    #[test]
    fn is_marker_bound_mirrors_marker_color_index() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("v1".into());
        assert!(t.is_marker_bound(48_000));
        assert!(!t.is_marker_bound(99_999));
    }

    #[test]
    fn set_bounce_status_updates_existing_take() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("v1".into());
        let id = t.takes()[0].id;

        assert!(t.set_bounce_status(id, BounceStatus::Done));
        assert_eq!(t.takes()[0].bounce_status, BounceStatus::Done);
    }

    #[test]
    fn set_bounce_path_updates_existing_take() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.create_take("v1".into());
        let id = t.takes()[0].id;
        let path = std::path::PathBuf::from("/tmp/v1.mp3");

        assert!(t.set_bounce_path(id, path.clone()));
        assert_eq!(t.takes()[0].bounce_path.as_deref(), Some(path.as_path()));
    }

    #[test]
    fn set_bounce_status_returns_false_for_unknown_take() {
        let mut t = timeline();
        assert!(!t.set_bounce_status(Uuid::new_v4(), BounceStatus::Pending));
    }

    #[test]
    fn secs_at_divides_by_sample_rate() {
        let t = timeline();
        assert_eq!(t.secs_at(0), 0);
        assert_eq!(t.secs_at(48_000), 1);
        assert_eq!(t.secs_at(96_000), 2);
        // Truncates toward zero (integer division).
        assert_eq!(t.secs_at(47_999), 0);
    }

    #[test]
    fn secs_at_handles_zero_sample_rate() {
        let t = Timeline::new(SampleRate(0));
        // Doesn't panic; treats rate as 1 so the value passes through.
        assert_eq!(t.secs_at(48_000), 48_000);
    }

    #[test]
    fn duration_secs_computes_span() {
        let t = timeline();
        assert_eq!(t.duration_secs(48_000, 96_000), 1);
        assert_eq!(t.duration_secs(0, 240_000), 5);
    }

    #[test]
    fn duration_secs_saturates_inverted_range_to_zero() {
        let t = timeline();
        assert_eq!(t.duration_secs(96_000, 48_000), 0);
    }

    #[test]
    fn since_last_marker_secs_uses_trailing_marker_as_anchor() {
        let mut t = timeline();
        t.mark(0);
        t.mark(96_000); // 2 seconds in
        // Current rel sample 144_000 (3s) — 1 sec since last marker.
        assert_eq!(t.since_last_marker_secs(144_000), 1);
    }

    #[test]
    fn since_last_marker_secs_zero_when_no_markers() {
        let t = timeline();
        // No markers — last is treated as 0; current_rel 0 → 0 secs.
        assert_eq!(t.since_last_marker_secs(0), 0);
        // Even with no markers, current_rel still measures from 0.
        assert_eq!(t.since_last_marker_secs(48_000), 1);
    }

    #[test]
    fn since_last_marker_secs_saturates_when_current_before_last_marker() {
        let mut t = timeline();
        t.mark(0);
        t.mark(96_000);
        // Querying with a current rel before the last marker
        // (shouldn't happen in practice) saturates rather than panicking.
        assert_eq!(t.since_last_marker_secs(48_000), 0);
    }
}
