//! Capped commit lanes for the Git sidebar.
//!
//! History is newest-first. The first parent stays in the commit's lane.
//! Extra parents open a lane to the right, up to three columns. A parent
//! that is not in the loaded list is a short stub, not another column that
//! runs down the sidebar. A commit that does not fit is left off the dots
//! so it is not painted on a rail that already belongs to someone else.

use std::collections::HashMap;
use std::collections::HashSet;

use crate::git::CommitSummary;

/// Columns drawn in the gutter. Three is enough to see a merge.
const MAX_LANES: usize = 3;
/// Horizontal pitch of one lane, in points.
pub(super) const COLUMN_PX: f32 = 12.0;
/// Left padding before the first lane.
const LANE_ORIGIN: f32 = 4.0;

/// One curve from a commit's lane to a parent's lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GraphEdge {
    pub(super) from_lane: usize,
    pub(super) to_lane: usize,
    /// The parent is not loaded, so the stroke ends inside the row.
    pub(super) stops: bool,
}

/// Lane assignment for one loaded commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GraphRow {
    pub(super) lane: usize,
    pub(super) is_merge: bool,
    pub(super) line_above: Vec<bool>,
    /// Column still occupied for the rows below. Painting uses [`Self::stroke_below`].
    pub(super) line_below: Vec<bool>,
    /// Vertical stroke drawn in this row. A curve that opens a lane already
    /// covers that column, so the stroke stays off.
    pub(super) stroke_below: Vec<bool>,
    pub(super) edges: Vec<GraphEdge>,
    pub(super) hidden_parents: usize,
    /// Every column was taken, so this row keeps the rails and draws no dot.
    pub(super) overlaid: bool,
}

/// Lane layout for the commits currently loaded in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CommitGraph {
    pub(super) width: usize,
    pub(super) rows: Vec<GraphRow>,
}

/// X of the subject text, just past the gutter.
pub(super) fn text_inset(width: usize) -> f32 {
    LANE_ORIGIN + crate::count_f32(width) * COLUMN_PX
}

/// Center of `lane` inside a row that starts at `left`.
pub(super) fn lane_center_x(left: f32, lane: usize) -> f32 {
    left + LANE_ORIGIN + crate::count_f32(lane) * COLUMN_PX + COLUMN_PX * 0.5
}

/// Lay out `commits` from newest to oldest.
pub(super) fn layout(commits: &[CommitSummary]) -> CommitGraph {
    let keys: Vec<&str> = commits.iter().map(|commit| commit.oid.as_str()).collect();
    let parents: Vec<Vec<&str>> = commits
        .iter()
        .map(|commit| commit.parents.iter().map(String::as_str).collect())
        .collect();
    let parent_rows: Vec<&[&str]> = parents.iter().map(Vec::as_slice).collect();
    layout_keys(&keys, &parent_rows)
}

fn layout_keys(keys: &[&str], parents: &[&[&str]]) -> CommitGraph {
    let mut index = HashMap::<&str, usize>::with_capacity(keys.len());
    for (position, key) in keys.iter().enumerate() {
        index.entry(*key).or_insert(position);
    }

    let mut columns = Columns::default();
    let mut drafted = Vec::with_capacity(keys.len());
    for position in 0..keys.len() {
        let split = split_parents(&index, position, parents_of(parents, position));
        drafted.push(columns.draft(position, &split));
    }

    let width = graph_width(&drafted);
    let rows = drafted
        .into_iter()
        .map(|row| finish_row(row, width))
        .collect();
    CommitGraph { width, rows }
}

fn parents_of<'a>(parents: &'a [&'a [&'a str]], position: usize) -> &'a [&'a str] {
    parents.get(position).copied().unwrap_or(&[])
}

struct ParentSplit {
    below: Vec<usize>,
    off_page: usize,
    above: usize,
}

fn split_parents(index: &HashMap<&str, usize>, position: usize, parents: &[&str]) -> ParentSplit {
    let mut seen = HashSet::new();
    let mut below = Vec::new();
    let mut off_page = 0;
    let mut above = 0;
    for parent in parents {
        if !seen.insert(*parent) {
            continue;
        }
        match index.get(parent).copied() {
            None => off_page += 1,
            Some(at) if at <= position => above += 1,
            Some(at) => below.push(at),
        }
    }
    ParentSplit {
        below,
        off_page,
        above,
    }
}

struct Draft {
    lane: usize,
    is_merge: bool,
    line_above: Vec<bool>,
    line_below: Vec<bool>,
    edges: Vec<GraphEdge>,
    hidden_parents: usize,
    overlaid: bool,
}

#[derive(Default)]
struct Columns(Vec<Option<usize>>);

impl Columns {
    fn occupied(&self) -> Vec<bool> {
        self.0.iter().map(Option::is_some).collect()
    }

    fn index_of(&self, target: usize) -> Option<usize> {
        self.0.iter().position(|slot| *slot == Some(target))
    }

    fn is_empty_slot(&self, lane: usize) -> bool {
        matches!(self.0.get(lane), Some(None))
    }

    fn claim(&mut self, position: usize) -> (usize, Vec<bool>, RowFit) {
        if let Some(lane) = self.index_of(position) {
            let line_above = self.occupied();
            self.0[lane] = None;
            return (lane, line_above, RowFit::Placed);
        }
        if let Some(lane) = self.0.iter().position(Option::is_none) {
            return (lane, self.occupied(), RowFit::Placed);
        }
        if self.0.len() < MAX_LANES {
            let mut line_above = self.occupied();
            self.0.push(None);
            line_above.push(false);
            return (self.0.len() - 1, line_above, RowFit::Placed);
        }
        (MAX_LANES - 1, self.occupied(), RowFit::Overlaid)
    }

    fn place(&mut self, target: usize, lane: usize, bias: SlotBias) -> Option<usize> {
        if let Some(found) = self.index_of(target) {
            return Some(found);
        }
        if matches!(bias, SlotBias::ThisLane) && self.is_empty_slot(lane) {
            self.0[lane] = Some(target);
            return Some(lane);
        }
        if let Some(slot) = self.first_empty_beside(lane) {
            self.0[slot] = Some(target);
            return Some(slot);
        }
        if self.is_empty_slot(lane) {
            self.0[lane] = Some(target);
            return Some(lane);
        }
        if self.0.len() < MAX_LANES {
            self.0.push(Some(target));
            return Some(self.0.len() - 1);
        }
        None
    }

    fn first_empty_beside(&self, lane: usize) -> Option<usize> {
        let right = (lane + 1..self.0.len()).find(|slot| self.0[*slot].is_none());
        let left = (0..lane.min(self.0.len())).find(|slot| self.0[*slot].is_none());
        right.or(left)
    }

    fn draft(&mut self, position: usize, split: &ParentSplit) -> Draft {
        let (lane, line_above, fit) = self.claim(position);
        let mut edges = Vec::new();
        let mut hidden = 0;
        let is_merge = split.below.len() + split.off_page + split.above > 1;
        let extra_off = self.place_parents(lane, fit, split, &mut edges, &mut hidden);
        let line_below = self.occupied();
        let extra_off = stub_first_missing(lane, fit, split, &mut edges, extra_off);
        let extra_off = stub_extra_missing(self, lane, fit, &mut edges, extra_off);
        hidden += extra_off;
        Draft {
            lane,
            is_merge,
            line_above,
            line_below,
            edges,
            hidden_parents: hidden,
            overlaid: matches!(fit, RowFit::Overlaid),
        }
    }

    fn place_parents(
        &mut self,
        lane: usize,
        fit: RowFit,
        split: &ParentSplit,
        edges: &mut Vec<GraphEdge>,
        hidden: &mut usize,
    ) -> usize {
        if matches!(fit, RowFit::Overlaid) {
            *hidden = split.below.len() + split.off_page + split.above;
            return 0;
        }
        let Some(first) = split.below.first().copied() else {
            return split.off_page;
        };
        remember(
            edges,
            hidden,
            lane,
            self.place(first, lane, SlotBias::ThisLane),
        );
        for target in split.below.iter().skip(1).copied() {
            remember(
                edges,
                hidden,
                lane,
                self.place(target, lane, SlotBias::OtherLane),
            );
        }
        split.off_page
    }
}

#[derive(Clone, Copy)]
enum SlotBias {
    ThisLane,
    OtherLane,
}

#[derive(Clone, Copy)]
enum RowFit {
    Placed,
    Overlaid,
}

fn remember(edges: &mut Vec<GraphEdge>, hidden: &mut usize, lane: usize, placed: Option<usize>) {
    let Some(placed) = placed else {
        *hidden += 1;
        return;
    };
    if placed == lane {
        return;
    }
    let edge = GraphEdge {
        from_lane: lane,
        to_lane: placed,
        stops: false,
    };
    if !edges.contains(&edge) {
        edges.push(edge);
    }
}

fn stub_first_missing(
    lane: usize,
    fit: RowFit,
    split: &ParentSplit,
    edges: &mut Vec<GraphEdge>,
    extra_off: usize,
) -> usize {
    if split.below.is_empty() && split.off_page > 0 && matches!(fit, RowFit::Placed) {
        // A stopping edge, not `line_below`. `line_below` is the stroke the
        // last row of a finished history leaves unpainted, which would hide
        // this stub. `remember` drops a same-lane edge, so push it directly.
        edges.push(GraphEdge {
            from_lane: lane,
            to_lane: lane,
            stops: true,
        });
        return split.off_page.saturating_sub(1);
    }
    extra_off
}

fn stub_extra_missing(
    columns: &Columns,
    lane: usize,
    fit: RowFit,
    edges: &mut Vec<GraphEdge>,
    extra_off: usize,
) -> usize {
    let lane_is_free = lane + 1 >= columns.0.len() || columns.is_empty_slot(lane + 1);
    let already_drawn = edges.iter().any(|edge| edge.to_lane == lane + 1);
    if extra_off > 0
        && matches!(fit, RowFit::Placed)
        && lane + 1 < MAX_LANES
        && !already_drawn
        && lane_is_free
    {
        edges.push(GraphEdge {
            from_lane: lane,
            to_lane: lane + 1,
            stops: true,
        });
        return extra_off - 1;
    }
    extra_off
}

fn graph_width(rows: &[Draft]) -> usize {
    let mut width = 1;
    for row in rows {
        width = width.max(row.line_below.len()).max(row.lane + 1);
        for edge in &row.edges {
            width = width.max(edge.to_lane + 1).max(edge.from_lane + 1);
        }
    }
    width.min(MAX_LANES)
}

fn finish_row(row: Draft, width: usize) -> GraphRow {
    let line_above = pad(&row.line_above, width);
    let line_below = pad(&row.line_below, width);
    let edges = row
        .edges
        .into_iter()
        .filter(|edge| edge.from_lane < width && edge.to_lane < width)
        .collect::<Vec<_>>();
    let stroke_below = stroke_below(&line_above, &line_below, &edges);
    GraphRow {
        lane: row.lane,
        is_merge: row.is_merge,
        line_above,
        line_below,
        stroke_below,
        edges,
        hidden_parents: row.hidden_parents,
        overlaid: row.overlaid,
    }
}

fn stroke_below(line_above: &[bool], line_below: &[bool], edges: &[GraphEdge]) -> Vec<bool> {
    let opened = edges
        .iter()
        .filter(|edge| !edge.stops && edge.to_lane != edge.from_lane)
        .map(|edge| edge.to_lane)
        .collect::<HashSet<_>>();
    line_below
        .iter()
        .enumerate()
        .map(|(lane, on)| {
            let above = line_above.get(lane).copied().unwrap_or(false);
            *on && (above || !opened.contains(&lane))
        })
        .collect()
}

fn pad(flags: &[bool], width: usize) -> Vec<bool> {
    let mut padded = flags.iter().copied().take(width).collect::<Vec<_>>();
    padded.resize(width, false);
    padded
}

#[cfg(test)]
mod tests {
    use super::CommitGraph;
    use super::GraphEdge;
    use super::layout_keys;

    fn lay(spec: &[(&str, &[&str])]) -> CommitGraph {
        let keys = spec.iter().map(|(key, _)| *key).collect::<Vec<_>>();
        let parents = spec.iter().map(|(_, parents)| *parents).collect::<Vec<_>>();
        layout_keys(&keys, &parents)
    }

    fn lanes(graph: &CommitGraph) -> Vec<usize> {
        graph.rows.iter().map(|row| row.lane).collect()
    }

    fn through(from_lane: usize, to_lane: usize) -> GraphEdge {
        GraphEdge {
            from_lane,
            to_lane,
            stops: false,
        }
    }

    fn stub(from_lane: usize, to_lane: usize) -> GraphEdge {
        GraphEdge {
            from_lane,
            to_lane,
            stops: true,
        }
    }

    #[test]
    fn empty_history_keeps_one_lane() {
        let graph = lay(&[]);
        assert_eq!(graph.width, 1, "an empty list still has a one-lane gutter");
        assert_eq!(graph.rows, [], "an empty list has no rows");
    }

    #[test]
    fn linear_history_stays_on_one_lane() {
        let graph = lay(&[("a", &["b"]), ("b", &["c"]), ("c", &[])]);
        assert_eq!(lanes(&graph), vec![0, 0, 0]);
        assert_eq!(graph.width, 1);
        for row in &graph.rows {
            assert_eq!(row.edges, []);
        }
        assert!(graph.rows.iter().all(|row| !row.is_merge));
    }

    #[test]
    fn off_page_parent_does_not_open_a_lane_or_continue() {
        let graph = lay(&[("tip", &["missing"]), ("older", &[])]);
        assert_eq!(graph.width, 1);
        assert!(!graph.rows[0].line_below[0]);
        assert!(!graph.rows[1].line_above[0]);
        assert_eq!(graph.rows[0].edges, vec![stub(0, 0)]);
        assert!(!graph.rows[0].is_merge);
    }

    #[test]
    fn merge_then_main_then_side_meets_at_the_base() {
        let graph = lay(&[("m", &["a", "s"]), ("a", &["b"]), ("s", &["b"]), ("b", &[])]);
        assert_eq!(lanes(&graph), vec![0, 0, 1, 0]);
        assert_eq!(graph.rows[0].edges, vec![through(0, 1)]);
        assert_eq!(graph.rows[2].edges, vec![through(1, 0)]);
        assert!(graph.rows[0].is_merge);
        assert!(graph.rows[0].stroke_below[0]);
        assert!(
            !graph.rows[0].stroke_below[1],
            "the curve that opens lane 1 replaces the vertical"
        );
    }

    #[test]
    fn newer_side_branch_keeps_its_lane_until_the_shared_parent() {
        let graph = lay(&[("m", &["a", "s"]), ("s", &["b"]), ("a", &["b"]), ("b", &[])]);
        assert_eq!(lanes(&graph), vec![0, 1, 0, 1]);
        assert_eq!(graph.rows[1].edges, [], "the side commit stays in its lane");
        assert_eq!(graph.rows[2].edges, vec![through(0, 1)]);
    }

    #[test]
    fn side_merge_keeps_both_parents() {
        let graph = lay(&[
            ("m", &["a", "s"]),
            ("s", &["a", "p"]),
            ("a", &[]),
            ("p", &[]),
        ]);
        assert_eq!(graph.rows[1].edges, vec![through(1, 0)]);
        assert!(graph.rows[1].line_below[1], "lane 1 continues to p");
        assert_eq!(lanes(&graph), vec![0, 1, 0, 1]);
        assert!(graph.rows[1].is_merge);
    }

    #[test]
    fn mainline_stays_when_the_side_commit_has_no_parent() {
        let graph = lay(&[("m", &["a", "s"]), ("s", &[]), ("a", &["b"]), ("b", &[])]);
        assert_eq!(lanes(&graph), vec![0, 1, 0, 0]);
        assert!(!graph.rows[1].line_below[1]);
        assert_eq!(graph.rows[1].edges, []);
    }

    #[test]
    fn newer_parent_has_no_downward_stroke() {
        let graph = lay(&[("parent", &[]), ("child", &["parent"])]);
        assert!(!graph.rows[1].line_below.iter().any(|on| *on));
        assert_eq!(graph.rows[1].edges, []);
        assert!(!graph.rows[1].is_merge);
    }

    #[test]
    fn parent_above_a_merge_is_not_an_off_page_stub() {
        let graph = lay(&[("p", &[]), ("m", &["a", "p"]), ("a", &[])]);
        assert!(graph.rows[1].is_merge);
        assert!(
            graph.rows[1].edges.iter().all(|drawn| !drawn.stops),
            "a parent already drawn above is not a stub"
        );
        assert_eq!(graph.width, 1);
    }

    #[test]
    fn duplicate_parent_is_not_a_merge() {
        let graph = lay(&[("m", &["a", "a"]), ("a", &[])]);
        assert!(!graph.rows[0].is_merge);
        assert_eq!(graph.rows[0].edges, []);
        assert_eq!(graph.width, 1);
    }

    #[test]
    fn repeated_off_page_merges_stay_two_lanes_wide() {
        let missing = ["gone-a", "gone-b"];
        let spec = [
            ("c0", missing.as_slice()),
            ("c1", missing.as_slice()),
            ("c2", missing.as_slice()),
            ("c3", missing.as_slice()),
            ("c4", missing.as_slice()),
            ("c5", missing.as_slice()),
        ];
        let graph = lay(&spec);
        assert_eq!(graph.width, 2);
        assert!(graph.rows.iter().all(|row| row.is_merge));
        assert!(
            graph
                .rows
                .iter()
                .all(|row| { row.edges == [stub(0, 0), stub(0, 1)] })
        );
        assert!(graph.rows.iter().all(|row| row.hidden_parents == 0));
    }

    #[test]
    fn eight_parents_cap_at_three_lanes() {
        let eight = ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"];
        let graph = lay(&[
            ("c", &eight),
            ("p0", &[]),
            ("p1", &[]),
            ("p2", &[]),
            ("p3", &[]),
            ("p4", &[]),
            ("p5", &[]),
            ("p6", &[]),
            ("p7", &[]),
        ]);
        assert_eq!(graph.width, 3);
        assert_eq!(graph.rows[0].hidden_parents, eight.len() - graph.width);
        assert!(!graph.rows[0].overlaid);
        assert_eq!(lanes(&graph)[..4], [0, 0, 1, 2]);
    }

    #[test]
    fn commit_past_the_lane_cap_is_not_drawn_on_a_live_rail() {
        let graph = lay(&[
            ("m", &["a", "b", "c"]),
            ("x", &["a"]),
            ("a", &[]),
            ("b", &[]),
            ("c", &[]),
        ]);
        assert!(graph.rows[1].overlaid);
        assert_eq!(graph.rows[1].edges, []);
        assert_eq!(graph.rows[1].hidden_parents, 1);
        assert_eq!(lanes(&graph), vec![0, 2, 0, 1, 2]);
        assert_eq!(graph.rows[0].edges.len(), 2);
    }
}
