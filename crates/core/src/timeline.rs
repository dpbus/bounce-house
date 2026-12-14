use std::path::{Path, PathBuf};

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

impl Take {
    pub fn has_bounce_in_flight(&self) -> bool {
        matches!(
            self.bounce_status,
            BounceStatus::Pending | BounceStatus::Bouncing
        )
    }

    /// A new take (fresh id) waiting to be bounced.
    fn pending(name: String, start_sample: u64, end_sample: u64, color_index: u8) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            start_sample,
            end_sample,
            color_index,
            bounce_path: None,
            bounce_status: BounceStatus::Pending,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeDirection {
    Above,
    Below,
}

/// Which segment a command means: where it starts. Adding markers after
/// it or merging elsewhere leaves it in place; a merge that removes its
/// start leaves it pointing at nothing, so a late command can't hit the
/// wrong segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentId(u64);

impl SegmentId {
    pub fn starting_at(sample: u64) -> Self {
        SegmentId(sample)
    }
}

/// What merging two segments would produce, from `Timeline::plan_merge`.
#[derive(Debug)]
pub struct MergePlan<'a> {
    pub start_sample: u64,
    /// Where the marker being removed sits.
    pub boundary_sample: u64,
    pub end_sample: u64,
    /// Index of the marker being removed. Segment i starts at marker i,
    /// so this is the later segment's index.
    pub boundary_marker_index: usize,
    pub merged_segment: usize,
    pub source: Option<&'a Take>,
    pub target: Option<&'a Take>,
}

impl<'a> MergePlan<'a> {
    /// The take whose name and color the merge keeps: the target's,
    /// else the source's. `None` when neither segment is named.
    pub fn name_source(&self) -> Option<&'a Take> {
        self.target.or(self.source)
    }

    /// The take the merge drops, name and bounce: the source, when the
    /// target is named too.
    pub fn replaced(&self) -> Option<&'a Take> {
        self.target.and(self.source)
    }
}

/// What a merge changed: `removed` are the takes it replaced, whose
/// bounces are now stale; `merged` is the new take spanning both
/// segments, or `None` when neither was named.
#[derive(Debug)]
pub struct Merge {
    pub removed: Vec<Take>,
    pub merged: Option<Take>,
}

/// Why a marker couldn't be added or removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerRefusal {
    InsideTake,
    NoMarker,
    TakeBoundary,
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

    /// One past the highest color in use, so a new take never repeats
    /// a color still on screen after merges shrink the list.
    pub fn next_take_color(&self) -> u8 {
        self.takes
            .iter()
            .map(|t| t.color_index)
            .max()
            .map_or(0, |c| c.wrapping_add(1))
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

    /// Whether the last marker can be deleted: it isn't the start marker
    /// and no take starts or ends on it.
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

    /// Adds a marker at `sample` anywhere in the recording. Refused
    /// inside a take, since that would split it.
    pub fn insert_marker(&mut self, sample: u64) -> Result<(), MarkerRefusal> {
        if self.take_around(sample).is_some() {
            return Err(MarkerRefusal::InsideTake);
        }
        if let Err(at) = self.markers.binary_search_by_key(&sample, |m| m.sample) {
            self.markers.insert(at, Marker { sample });
        }
        Ok(())
    }

    /// Removes the marker at `sample`, joining the parts either side.
    /// The first and last markers bound the recording and stay, and
    /// so does any marker a take starts or ends on.
    pub fn remove_marker(&mut self, sample: u64) -> Result<(), MarkerRefusal> {
        let at = self
            .markers
            .binary_search_by_key(&sample, |m| m.sample)
            .map_err(|_| MarkerRefusal::NoMarker)?;
        if at == 0 || at == self.markers.len() - 1 {
            return Err(MarkerRefusal::NoMarker);
        }
        if self
            .takes
            .iter()
            .any(|t| t.start_sample == sample || t.end_sample == sample)
        {
            return Err(MarkerRefusal::TakeBoundary);
        }
        self.markers.remove(at);
        Ok(())
    }

    /// The take `sample` falls strictly inside.
    pub fn take_around(&self, sample: u64) -> Option<&Take> {
        self.takes
            .iter()
            .find(|t| t.start_sample < sample && sample < t.end_sample)
    }

    /// The row of the segment holding `sample`; at the very end, the
    /// last one.
    pub fn segment_at(&self, sample: u64) -> Option<usize> {
        self.segments()
            .position(|(start, end)| start <= sample && sample < end)
            .or_else(|| {
                self.last_segment()
                    .filter(|_| self.end_marker() == Some(sample))
            })
    }

    /// The row of the segment that ends on `sample`.
    pub fn segment_ending_at(&self, sample: u64) -> Option<usize> {
        self.segments().position(|(_, end)| end == sample)
    }

    fn end_marker(&self) -> Option<u64> {
        self.markers.last().map(|m| m.sample)
    }

    pub fn delete_last_marker(&mut self) -> bool {
        if !self.last_marker_unbound() {
            return false;
        }
        self.markers.pop();
        true
    }

    /// The segment `index` rows down, oldest first.
    pub fn segment_id(&self, index: usize) -> Option<SegmentId> {
        self.segments()
            .nth(index)
            .map(|(start, _)| SegmentId(start))
    }

    /// The span of the segment `id` names, if it's still there.
    pub fn segment(&self, id: SegmentId) -> Option<(u64, u64)> {
        self.segments().find(|&(start, _)| start == id.0)
    }

    fn segment_index(&self, id: SegmentId) -> Option<usize> {
        self.segments().position(|(start, _)| start == id.0)
    }

    pub fn last_segment(&self) -> Option<usize> {
        self.markers.len().checked_sub(2)
    }

    /// Name the segment `id`. Returns `None` if the segment doesn't
    /// exist or is already a take.
    pub fn create_take(&mut self, id: SegmentId, name: String) -> Option<&Take> {
        let (start_sample, end_sample) = self.segment(id)?;
        if self.take_starting_at(start_sample).is_some() {
            return None;
        }
        let take = Take::pending(name, start_sample, end_sample, self.next_take_color());
        Some(self.insert_take(take))
    }

    /// Describe merging the segment `source` into its neighbor, without
    /// changing anything. `None` if there's no such neighbor.
    pub fn plan_merge(&self, source: SegmentId, target: MergeDirection) -> Option<MergePlan<'_>> {
        let source = self.segment_index(source)?;
        let target_index = match target {
            MergeDirection::Above => source.checked_sub(1)?,
            MergeDirection::Below => source + 1,
        };
        let (source_start, source_end) = self.segments().nth(source)?;
        let (target_start, target_end) = self.segments().nth(target_index)?;
        Some(MergePlan {
            start_sample: source_start.min(target_start),
            boundary_sample: source_start.max(target_start),
            end_sample: source_end.max(target_end),
            boundary_marker_index: source.max(target_index),
            merged_segment: source.min(target_index),
            source: self.take_starting_at(source_start),
            target: self.take_starting_at(target_start),
        })
    }

    /// Merge the segment `source` into its neighbor by removing the
    /// marker between them. See `MergePlan::name_source` for naming. A
    /// merged take is a new take with a fresh id, since its audio
    /// differs from either original.
    pub fn merge_segments(&mut self, source: SegmentId, target: MergeDirection) -> Option<Merge> {
        let plan = self.plan_merge(source, target)?;
        let boundary_marker_index = plan.boundary_marker_index;
        let merged = plan.name_source().map(|t| {
            Take::pending(
                t.name.clone(),
                plan.start_sample,
                plan.end_sample,
                t.color_index,
            )
        });
        let removed: Vec<Take> = [plan.source, plan.target]
            .into_iter()
            .flatten()
            .cloned()
            .collect();

        self.markers.remove(boundary_marker_index);
        self.takes.retain(|t| removed.iter().all(|r| r.id != t.id));
        if let Some(take) = &merged {
            self.insert_take(take.clone());
        }
        Some(Merge { removed, merged })
    }

    pub fn take_starting_at(&self, sample: u64) -> Option<&Take> {
        self.takes.iter().find(|t| t.start_sample == sample)
    }

    /// Insert keeping takes ordered by start.
    fn insert_take(&mut self, take: Take) -> &Take {
        let at = self
            .takes
            .partition_point(|t| t.start_sample < take.start_sample);
        self.takes.insert(at, take);
        &self.takes[at]
    }

    pub fn take(&self, take_id: Uuid) -> Option<&Take> {
        self.takes.iter().find(|t| t.id == take_id)
    }

    /// Takes the name off a take, leaving its markers. Returns it.
    pub fn delete_take(&mut self, take_id: Uuid) -> Option<Take> {
        let at = self.takes.iter().position(|t| t.id == take_id)?;
        Some(self.takes.remove(at))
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

    /// Points takes bounced into `from` at the same files in `to`, the
    /// folder moved there.
    pub fn move_bounces(&mut self, from: &Path, to: &Path) {
        for take in &mut self.takes {
            if let Some(path) = &mut take.bounce_path
                && path.parent() == Some(from)
                && let Some(file) = path.file_name()
            {
                *path = to.join(file);
            }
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

    fn name_last(t: &mut Timeline, name: String) -> Option<&Take> {
        let last = t.segment_id(t.last_segment()?)?;
        t.create_take(last, name)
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
        name_last(&mut t, "v1".into());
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
        name_last(&mut t, "v1".into());
        // Last marker is now bound to a take — refuse delete.
        assert!(!t.delete_last_marker());
        assert_eq!(t.markers().len(), 2);
    }

    fn samples(t: &Timeline) -> Vec<u64> {
        t.markers().iter().map(|m| m.sample).collect()
    }

    #[test]
    fn insert_marker_splits_a_part_in_the_middle() {
        let mut t = timeline();
        t.mark(0);
        t.mark(96_000);
        assert_eq!(t.insert_marker(48_000), Ok(()));
        assert_eq!(t.insert_marker(48_000), Ok(()));
        assert_eq!(samples(&t), [0, 48_000, 96_000]);
    }

    #[test]
    fn insert_marker_refuses_inside_a_take_but_not_on_its_edges() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        name_last(&mut t, "verse".into());
        assert_eq!(t.insert_marker(60_000), Err(MarkerRefusal::InsideTake));
        assert_eq!(t.insert_marker(48_000), Ok(()));
        assert_eq!(t.insert_marker(24_000), Ok(()));
        assert_eq!(samples(&t), [0, 24_000, 48_000, 96_000]);
    }

    #[test]
    fn remove_marker_joins_parts_unless_a_take_or_the_ends_need_it() {
        let mut t = timeline();
        for m in [0, 24_000, 48_000, 96_000] {
            t.mark(m);
        }
        name_last(&mut t, "verse".into());
        assert_eq!(t.remove_marker(48_000), Err(MarkerRefusal::TakeBoundary));
        assert_eq!(t.remove_marker(0), Err(MarkerRefusal::NoMarker));
        assert_eq!(t.remove_marker(96_000), Err(MarkerRefusal::NoMarker));
        assert_eq!(t.remove_marker(30_000), Err(MarkerRefusal::NoMarker));
        assert_eq!(t.remove_marker(24_000), Ok(()));
        assert_eq!(samples(&t), [0, 48_000, 96_000]);
    }

    #[test]
    fn segment_at_finds_the_part_holding_a_sample() {
        let mut t = timeline();
        for m in [0, 48_000, 96_000] {
            t.mark(m);
        }
        assert_eq!(t.segment_at(0), Some(0));
        assert_eq!(t.segment_at(48_000), Some(1));
        assert_eq!(t.segment_at(96_000), Some(1));
        assert_eq!(t.segment_at(100_000), None);
        assert_eq!(t.segment_ending_at(48_000), Some(0));
        assert_eq!(t.segment_ending_at(0), None);
    }

    #[test]
    fn create_take_spans_its_segment() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        assert!(name_last(&mut t, "verse".into()).is_some());
        let take = &t.takes()[0];
        assert_eq!(take.start_sample, 48_000);
        assert_eq!(take.end_sample, 96_000);
        assert_eq!(take.name, "verse");
    }

    #[test]
    fn create_take_assigns_unique_ids_and_advancing_colors() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        name_last(&mut t, "a".into());
        t.mark(96_000);
        name_last(&mut t, "b".into());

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
    fn last_segment_indexes_the_newest_span() {
        let mut t = timeline();
        assert_eq!(t.last_segment(), None);
        t.mark(0);
        assert_eq!(t.last_segment(), None);
        t.mark(48_000);
        t.mark(96_000);
        assert_eq!(t.last_segment(), Some(1));
    }

    #[test]
    fn create_take_names_earlier_segment_after_later_markers() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        t.mark(144_000);

        let take = t
            .create_take(t.segment_id(0).unwrap(), "intro".into())
            .unwrap();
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
    fn create_take_rejects_already_named_segment() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(
            t.create_take(t.segment_id(0).unwrap(), "first".into())
                .is_some()
        );
        assert!(
            t.create_take(t.segment_id(0).unwrap(), "again".into())
                .is_none()
        );
        assert_eq!(t.takes().len(), 1);
    }

    #[test]
    fn create_take_rejects_a_segment_that_isnt_there() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        assert!(t.create_take(SegmentId(10_000), "nope".into()).is_none());
    }

    #[test]
    fn a_segment_keeps_its_id_as_markers_are_added() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        let first = t.segment_id(0).unwrap();
        t.mark(96_000);
        assert_eq!(t.segment(first), Some((0, 48_000)));
    }

    #[test]
    fn merging_retires_the_later_segments_id() {
        let mut t = three_segments();
        let later = t.segment_id(1).unwrap();
        t.merge_segments(later, MergeDirection::Above);
        assert_eq!(t.segment(later), None);
        assert!(t.create_take(later, "late".into()).is_none());
    }

    #[test]
    fn create_take_keeps_takes_sorted_by_start() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);
        t.mark(144_000);

        t.create_take(t.segment_id(2).unwrap(), "c".into());
        t.create_take(t.segment_id(0).unwrap(), "a".into());
        t.create_take(t.segment_id(1).unwrap(), "b".into());

        let names: Vec<_> = t.takes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b", "c"]);
    }

    /// Markers at 0, 1s, 2s, 3s: three segments, all unnamed.
    fn three_segments() -> Timeline {
        let mut t = timeline();
        for sample in [0, 48_000, 96_000, 144_000] {
            t.mark(sample);
        }
        t
    }

    fn marker_samples(t: &Timeline) -> Vec<u64> {
        t.markers().iter().map(|m| m.sample).collect()
    }

    #[test]
    fn plan_merge_describes_without_changing_anything() {
        let mut t = three_segments();
        t.create_take(t.segment_id(2).unwrap(), "Chorus".into());

        let plan = t
            .plan_merge(t.segment_id(1).unwrap(), MergeDirection::Below)
            .unwrap();

        assert_eq!(plan.start_sample, 48_000);
        assert_eq!(plan.boundary_sample, 96_000);
        assert_eq!(plan.end_sample, 144_000);
        assert_eq!(plan.boundary_marker_index, 2);
        assert_eq!(plan.merged_segment, 1);
        assert!(plan.source.is_none());
        assert_eq!(plan.name_source().map(|t| t.name.as_str()), Some("Chorus"));
        assert_eq!(t.markers().len(), 4);
    }

    #[test]
    fn colors_after_a_merge_dont_repeat_a_remaining_take() {
        let mut t = three_segments();
        for (segment, name) in ["A", "B", "C"].into_iter().enumerate() {
            t.create_take(t.segment_id(segment).unwrap(), name.into());
        }
        t.merge_segments(t.segment_id(0).unwrap(), MergeDirection::Below);

        let in_use: Vec<u8> = t.takes().iter().map(|t| t.color_index).collect();
        assert!(!in_use.contains(&t.next_take_color()), "{in_use:?}");
    }

    #[test]
    fn merge_unnamed_segments_just_removes_the_marker() {
        let mut t = three_segments();
        let merge = t
            .merge_segments(t.segment_id(1).unwrap(), MergeDirection::Above)
            .unwrap();

        assert_eq!(marker_samples(&t), vec![0, 96_000, 144_000]);
        assert!(merge.removed.is_empty());
        assert!(merge.merged.is_none());
        assert!(t.takes().is_empty());
    }

    #[test]
    fn merge_keeps_target_name_and_spans_both_segments() {
        let mut t = three_segments();
        t.create_take(t.segment_id(1).unwrap(), "Verse".into());
        let chorus_id = t
            .create_take(t.segment_id(2).unwrap(), "Chorus".into())
            .unwrap()
            .id;

        let merge = t
            .merge_segments(t.segment_id(1).unwrap(), MergeDirection::Below)
            .unwrap();

        let merged = merge.merged.unwrap();
        assert_eq!(merged.name, "Chorus");
        assert_eq!((merged.start_sample, merged.end_sample), (48_000, 144_000));
        assert_ne!(merged.id, chorus_id, "merged audio gets a fresh take");
        assert_eq!(merge.removed.len(), 2);
        assert_eq!(marker_samples(&t), vec![0, 48_000, 144_000]);
        let names: Vec<_> = t.takes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Chorus"]);
    }

    #[test]
    fn merge_into_unnamed_target_keeps_source_name() {
        let mut t = three_segments();
        t.create_take(t.segment_id(1).unwrap(), "Verse".into());

        let merge = t
            .merge_segments(t.segment_id(1).unwrap(), MergeDirection::Above)
            .unwrap();

        let merged = merge.merged.unwrap();
        assert_eq!(merged.name, "Verse");
        assert_eq!((merged.start_sample, merged.end_sample), (0, 96_000));
        assert_eq!(merge.removed.len(), 1);
    }

    #[test]
    fn merge_unnamed_source_into_named_target() {
        let mut t = three_segments();
        t.create_take(t.segment_id(2).unwrap(), "Chorus".into());

        let merged = t
            .merge_segments(t.segment_id(1).unwrap(), MergeDirection::Below)
            .unwrap()
            .merged
            .unwrap();

        assert_eq!(merged.name, "Chorus");
        assert_eq!((merged.start_sample, merged.end_sample), (48_000, 144_000));
    }

    #[test]
    fn merged_take_is_pending_without_a_bounce() {
        let mut t = three_segments();
        let id = t
            .create_take(t.segment_id(1).unwrap(), "Verse".into())
            .unwrap()
            .id;
        t.set_bounce_status(id, BounceStatus::Done);
        t.set_bounce_path(id, PathBuf::from("/tmp/Verse.mp3"));

        let merged = t
            .merge_segments(t.segment_id(1).unwrap(), MergeDirection::Above)
            .unwrap()
            .merged
            .unwrap();

        assert_eq!(merged.bounce_status, BounceStatus::Pending);
        assert!(merged.bounce_path.is_none());
    }

    #[test]
    fn merge_keeps_other_takes_in_order() {
        let mut t = three_segments();
        t.create_take(t.segment_id(0).unwrap(), "Intro".into());
        t.create_take(t.segment_id(2).unwrap(), "Outro".into());

        t.merge_segments(t.segment_id(1).unwrap(), MergeDirection::Below);

        let names: Vec<_> = t.takes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Intro", "Outro"]);
    }

    #[test]
    fn merge_rejects_missing_neighbor() {
        let mut t = three_segments();
        assert!(
            t.merge_segments(t.segment_id(0).unwrap(), MergeDirection::Above)
                .is_none()
        );
        assert!(
            t.merge_segments(t.segment_id(2).unwrap(), MergeDirection::Below)
                .is_none()
        );
        assert!(
            t.merge_segments(SegmentId(999_999), MergeDirection::Above)
                .is_none()
        );
        assert_eq!(t.markers().len(), 4, "failed merges change nothing");
    }

    #[test]
    fn rename_take_updates_name() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        let id = name_last(&mut t, "v1".into()).unwrap().id;

        assert!(t.rename_take(id, "Chorus".into()));
        assert_eq!(t.take(id).unwrap().name, "Chorus");
    }

    #[test]
    fn rename_take_rejects_unknown_id_and_unchanged_name() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        let id = name_last(&mut t, "v1".into()).unwrap().id;

        assert!(!t.rename_take(Uuid::new_v4(), "x".into()));
        assert!(!t.rename_take(id, "v1".into()));
    }

    #[test]
    fn create_take_gives_out_of_order_takes_distinct_colors() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        t.mark(96_000);

        t.create_take(t.segment_id(1).unwrap(), "later".into());
        t.create_take(t.segment_id(0).unwrap(), "earlier".into());

        let colors: Vec<_> = t.takes().iter().map(|t| t.color_index).collect();
        assert_eq!(colors, vec![1, 0]);
    }

    #[test]
    fn marker_color_index_finds_take_at_endpoint() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        name_last(&mut t, "v1".into());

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
        name_last(&mut t, "a".into());
        // Add another take that starts where the previous ended.
        t.mark(96_000);
        name_last(&mut t, "b".into());
        // Sample 48_000 is BOTH end of take 0 AND start of take 1.
        // Should prefer the end (take 0 → color 0).
        assert_eq!(t.marker_color_index(48_000), Some(0));
    }

    #[test]
    fn is_marker_bound_mirrors_marker_color_index() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        name_last(&mut t, "v1".into());
        assert!(t.is_marker_bound(48_000));
        assert!(!t.is_marker_bound(99_999));
    }

    #[test]
    fn set_bounce_status_updates_existing_take() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        name_last(&mut t, "v1".into());
        let id = t.takes()[0].id;

        assert!(t.set_bounce_status(id, BounceStatus::Done));
        assert_eq!(t.takes()[0].bounce_status, BounceStatus::Done);
    }

    #[test]
    fn set_bounce_path_updates_existing_take() {
        let mut t = timeline();
        t.mark(0);
        t.mark(48_000);
        name_last(&mut t, "v1".into());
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
