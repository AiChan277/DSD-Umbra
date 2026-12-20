//! Undoable Color page node graph editing operations (`SPEC_COLOR_PAGE.md` §5.3–§5.4, M4-04).
//!
//! Every function operates purely on [`NodeGraph`] / [`Project`] so menus, shortcuts,
//! Rhai scripts and the Node Editor canvas share one implementation.

use crate::color_graph::{
    ColorNode, ColorNodeKind, Corrector, Edge, Grade, GradeOwner, NodeGraph, Port, PowerWindow,
    WindowShape,
};
use crate::ids::{ClipId, ColorNodeId, GradeId, TimelineId};
use crate::project::Project;
use crate::timeline::CompositeMode;
use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

/// Structural snapshot of a [`NodeGraph`] independent of ULID timestamps, used by
/// M4-04 tests and `tests/ui/color_nodes.rhai` for exact RON comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeGraphSnapshot {
    pub nodes: Vec<NodeSnap>,
    pub edges: Vec<(u16, Port, u16, Port)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSnap {
    pub num: u16,
    pub kind: String,
    pub label: String,
    pub enabled: bool,
    pub windows: usize,
}

impl NodeGraphSnapshot {
    #[must_use]
    pub fn from_graph(graph: &NodeGraph) -> Self {
        let num_of = |id: ColorNodeId| -> u16 {
            graph.nodes.iter().find(|n| n.id == id).map_or(0, |n| match n.kind {
                ColorNodeKind::Source => 0,
                ColorNodeKind::Output => 9999,
                _ => n.label_number,
            })
        };
        let mut nodes: Vec<NodeSnap> = graph
            .nodes
            .iter()
            .map(|n| NodeSnap {
                num: match n.kind {
                    ColorNodeKind::Source => 0,
                    ColorNodeKind::Output => 9999,
                    _ => n.label_number,
                },
                kind: match &n.kind {
                    ColorNodeKind::Source => "Source".into(),
                    ColorNodeKind::Output => "Output".into(),
                    ColorNodeKind::Corrector(_) => "Corrector".into(),
                    ColorNodeKind::Outside { .. } => "Outside".into(),
                    ColorNodeKind::ParallelMixer { inputs } => format!("ParallelMixer({inputs})"),
                    ColorNodeKind::LayerMixer { modes } => format!("LayerMixer({})", modes.len()),
                    ColorNodeKind::KeyMixer { ops, .. } => format!("KeyMixer({})", ops.len()),
                    ColorNodeKind::Splitter => "Splitter".into(),
                    ColorNodeKind::Combiner => "Combiner".into(),
                    ColorNodeKind::Shared { .. } => "Shared".into(),
                    ColorNodeKind::Compound { .. } => "Compound".into(),
                    ColorNodeKind::ColorSpaceTransform { .. } => "CST".into(),
                    ColorNodeKind::CustomWgsl { .. } => "CustomWgsl".into(),
                },
                label: n.label.clone(),
                enabled: n.enabled,
                windows: match &n.kind {
                    ColorNodeKind::Corrector(c) => c.windows.iter().filter(|w| w.enabled).count(),
                    ColorNodeKind::Outside { corrector, .. } => {
                        corrector.windows.iter().filter(|w| w.enabled).count()
                    }
                    _ => 0,
                },
            })
            .collect();
        nodes.sort_by_key(|n| n.num);
        let mut edges: Vec<(u16, Port, u16, Port)> = graph
            .edges
            .iter()
            .map(|e| (num_of(e.from.0), e.from.1, num_of(e.to.0), e.to.1))
            .collect();
        edges.sort_by_key(|e| (e.0, port_key(e.1), e.2, port_key(e.3)));
        Self { nodes, edges }
    }

    #[must_use]
    pub fn to_ron_pretty(&self) -> String {
        ron::ser::to_string_pretty(
            self,
            ron::ser::PrettyConfig::new().new_line("\n").compact_arrays(true),
        )
        .unwrap_or_default()
    }
}

const fn port_key(p: Port) -> (u8, u8) {
    match p {
        Port::Rgb(i) => (0, i),
        Port::Key(i) => (1, i),
    }
}

/// Find or create a `Grade` for `owner` on `project`, returning its active `NodeGraph`.
pub fn ensure_grade_graph_mut(project: &mut Project, owner: GradeOwner) -> &mut NodeGraph {
    let idx = if let Some(i) = project.grades.iter().position(|(o, _)| *o == owner) {
        i
    } else {
        if let GradeOwner::Clip(clip_id) = owner {
            for tl in &mut project.timelines {
                for t in &mut tl.video_tracks {
                    if let Some(c) = t.clips.iter_mut().find(|c| c.id == clip_id) {
                        c.has_grade = true;
                    }
                }
            }
        }
        let g = Grade {
            id: GradeId::new(),
            versions: vec![("Version 1".to_owned(), NodeGraph::default_clip_graph())],
            active_version: 0,
            bypass: false,
        };
        project.grades.push((owner, g));
        project.grades.len() - 1
    };
    let g = &mut project.grades[idx].1;
    if g.versions.is_empty() {
        g.versions.push(("Version 1".to_owned(), NodeGraph::default_clip_graph()));
        g.active_version = 0;
    }
    let v = g.active_version.min(g.versions.len() - 1);
    &mut g.versions[v].1
}

/// Return the immutable active `NodeGraph` for `owner`, if any.
#[must_use]
pub fn grade_graph<'a>(project: &'a Project, owner: &GradeOwner) -> Option<&'a NodeGraph> {
    let (_, g) = project.grades.iter().find(|(o, _)| o == owner)?;
    g.versions.get(g.active_version).or_else(|| g.versions.first()).map(|(_, ng)| ng)
}

/// Resolve the active timeline id and first video clip id for default grading target.
#[must_use]
pub fn default_clip_target(project: &Project) -> Option<(TimelineId, ClipId)> {
    let tl_id = project.active_timeline?;
    let tl = project.timeline(tl_id)?;
    let cid = tl.video_tracks.iter().flat_map(|t| &t.clips).next()?.id;
    Some((tl_id, cid))
}

fn next_label_number(graph: &NodeGraph) -> u16 {
    graph
        .nodes
        .iter()
        .filter(|n| !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output))
        .map(|n| n.label_number)
        .max()
        .unwrap_or(0)
        + 1
}

fn source_id(graph: &NodeGraph) -> CoreResult<ColorNodeId> {
    graph
        .nodes
        .iter()
        .find(|n| matches!(n.kind, ColorNodeKind::Source))
        .map(|n| n.id)
        .ok_or_else(|| CoreError::EditRejected("node graph has no Source node".into()))
}

fn output_id(graph: &NodeGraph) -> CoreResult<ColorNodeId> {
    graph
        .nodes
        .iter()
        .find(|n| matches!(n.kind, ColorNodeKind::Output))
        .map(|n| n.id)
        .ok_or_else(|| CoreError::EditRejected("node graph has no Output node".into()))
}

fn fallback_selected(graph: &NodeGraph, selected: Option<ColorNodeId>) -> CoreResult<ColorNodeId> {
    if let Some(id) = selected
        && graph
            .nodes
            .iter()
            .any(|n| n.id == id && !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output))
    {
        return Ok(id);
    }
    graph
        .nodes
        .iter()
        .rfind(|n| !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output))
        .map(|n| n.id)
        .or_else(|| source_id(graph).ok())
        .ok_or_else(|| CoreError::EditRejected("node graph has no selectable node".into()))
}

fn make_node(graph: &NodeGraph, kind: ColorNodeKind, pos: [f32; 2]) -> ColorNode {
    ColorNode {
        id: ColorNodeId::new(),
        label_number: next_label_number(graph),
        label: String::new(),
        enabled: true,
        position: pos,
        kind,
    }
}

fn node_pos(graph: &NodeGraph, id: ColorNodeId) -> [f32; 2] {
    graph.node(id).map_or([200.0, 0.0], |n| n.position)
}

/// `color.add_serial` (`Alt+S`): insert a new node after `selected` on its RGB path;
/// routes `selected`'s Key output to the new node's Key input (`SPEC_COLOR 5.4`).
pub fn add_serial(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
    kind: ColorNodeKind,
) -> CoreResult<ColorNodeId> {
    let sel = fallback_selected(graph, selected)?;
    let p = node_pos(graph, sel);
    let new_node = make_node(graph, kind, [p[0] + 180.0, p[1]]);
    let new_id = new_node.id;
    let is_outside = matches!(new_node.kind, ColorNodeKind::Outside { .. });

    let old_rgb_out: Vec<Edge> = graph
        .edges
        .iter()
        .filter(|e| e.from.0 == sel && matches!(e.from.1, Port::Rgb(0)))
        .copied()
        .collect();
    graph.edges.retain(|e| !(e.from.0 == sel && matches!(e.from.1, Port::Rgb(0))));

    graph.nodes.push(new_node);
    graph.edges.push(Edge { from: (sel, Port::Rgb(0)), to: (new_id, Port::Rgb(0)) });
    if is_outside || !matches!(graph.node(sel).map(|n| &n.kind), Some(ColorNodeKind::Source)) {
        graph.edges.push(Edge { from: (sel, Port::Key(0)), to: (new_id, Port::Key(0)) });
    }
    for e in old_rgb_out {
        graph.edges.push(Edge { from: (new_id, Port::Rgb(0)), to: e.to });
    }
    Ok(new_id)
}

/// `color.add_serial_before` (`Shift+S`): insert a new Corrector immediately before `selected`.
pub fn add_serial_before(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
) -> CoreResult<ColorNodeId> {
    let sel = fallback_selected(graph, selected)?;
    if matches!(graph.node(sel).map(|n| &n.kind), Some(ColorNodeKind::Source)) {
        return add_serial(graph, Some(sel), ColorNodeKind::Corrector(Box::default()));
    }
    let p = node_pos(graph, sel);
    let new_node = make_node(graph, ColorNodeKind::Corrector(Box::default()), [p[0] - 180.0, p[1]]);
    let new_id = new_node.id;

    let incoming_rgb: Option<Edge> =
        graph.edges.iter().find(|e| e.to == (sel, Port::Rgb(0))).copied();
    graph.edges.retain(|e| e.to != (sel, Port::Rgb(0)));
    graph.nodes.push(new_node);
    if let Some(e) = incoming_rgb {
        graph.edges.push(Edge { from: e.from, to: (new_id, Port::Rgb(0)) });
    } else {
        let src = source_id(graph)?;
        graph.edges.push(Edge { from: (src, Port::Rgb(0)), to: (new_id, Port::Rgb(0)) });
    }
    graph.edges.push(Edge { from: (new_id, Port::Rgb(0)), to: (sel, Port::Rgb(0)) });
    Ok(new_id)
}

/// `color.append_node` (`Alt+K`): append a new Corrector right before `Output`.
pub fn append_node(graph: &mut NodeGraph) -> CoreResult<ColorNodeId> {
    let out = output_id(graph)?;
    let p = node_pos(graph, out);
    let new_node = make_node(graph, ColorNodeKind::Corrector(Box::default()), [p[0] - 160.0, p[1]]);
    let new_id = new_node.id;
    let prev = graph.edges.iter().find(|e| e.to == (out, Port::Rgb(0))).copied();
    graph.edges.retain(|e| e.to != (out, Port::Rgb(0)));
    graph.nodes.push(new_node);
    if let Some(e) = prev {
        graph.edges.push(Edge { from: e.from, to: (new_id, Port::Rgb(0)) });
    } else {
        let src = source_id(graph)?;
        graph.edges.push(Edge { from: (src, Port::Rgb(0)), to: (new_id, Port::Rgb(0)) });
    }
    graph.edges.push(Edge { from: (new_id, Port::Rgb(0)), to: (out, Port::Rgb(0)) });
    Ok(new_id)
}

/// Shared implementation of `color.add_parallel` (`Alt+P`) and `color.add_layer` (`Alt+L`).
pub fn add_parallel_or_layer(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
    is_layer: bool,
) -> CoreResult<ColorNodeId> {
    let sel = fallback_selected(graph, selected)?;
    let p = node_pos(graph, sel);
    let upstream = graph
        .edges
        .iter()
        .find(|e| e.to == (sel, Port::Rgb(0)))
        .map(|e| e.from)
        .unwrap_or((source_id(graph)?, Port::Rgb(0)));

    // If `sel` already feeds a matching mixer, add another branch directly into it.
    let existing_mixer = graph.edges.iter().find_map(|e| {
        if e.from.0 != sel || !matches!(e.from.1, Port::Rgb(0)) {
            return None;
        }
        let n = graph.node(e.to.0)?;
        let matches_kind = if is_layer {
            matches!(n.kind, ColorNodeKind::LayerMixer { .. })
        } else {
            matches!(n.kind, ColorNodeKind::ParallelMixer { .. })
        };
        matches_kind.then_some(n.id)
    });

    if let Some(mixer_id) = existing_mixer {
        let next_idx = graph
            .edges
            .iter()
            .filter(|e| e.to.0 == mixer_id && matches!(e.to.1, Port::Rgb(_)))
            .map(|e| match e.to.1 {
                Port::Rgb(i) => i,
                Port::Key(i) => i,
            })
            .max()
            .map_or(0, |m| m + 1);
        let branch = make_node(
            graph,
            ColorNodeKind::Corrector(Box::default()),
            [p[0], p[1] + 120.0 * f32::from(next_idx)],
        );
        let branch_id = branch.id;
        graph.nodes.push(branch);
        graph.edges.push(Edge { from: upstream, to: (branch_id, Port::Rgb(0)) });
        graph
            .edges
            .push(Edge { from: (branch_id, Port::Rgb(0)), to: (mixer_id, Port::Rgb(next_idx)) });
        if let Some(m) = graph.nodes.iter_mut().find(|n| n.id == mixer_id) {
            match &mut m.kind {
                ColorNodeKind::ParallelMixer { inputs } => {
                    *inputs = (*inputs).max(next_idx + 1);
                }
                ColorNodeKind::LayerMixer { modes } => {
                    while modes.len() <= usize::from(next_idx) {
                        modes.push(CompositeMode::Normal);
                    }
                }
                _ => {}
            }
        }
        return Ok(branch_id);
    }

    let branch = make_node(graph, ColorNodeKind::Corrector(Box::default()), [p[0], p[1] + 120.0]);
    let branch_id = branch.id;
    let downstream: Vec<Edge> = graph
        .edges
        .iter()
        .filter(|e| e.from.0 == sel && matches!(e.from.1, Port::Rgb(0)))
        .copied()
        .collect();
    graph.edges.retain(|e| !(e.from.0 == sel && matches!(e.from.1, Port::Rgb(0))));
    graph.nodes.push(branch);

    let mixer_kind = if is_layer {
        ColorNodeKind::LayerMixer { modes: vec![CompositeMode::Normal, CompositeMode::Normal] }
    } else {
        ColorNodeKind::ParallelMixer { inputs: 2 }
    };
    let mixer = make_node(graph, mixer_kind, [p[0] + 180.0, p[1] + 60.0]);
    let mixer_id = mixer.id;
    graph.nodes.push(mixer);

    graph.edges.push(Edge { from: upstream, to: (branch_id, Port::Rgb(0)) });
    graph.edges.push(Edge { from: (sel, Port::Rgb(0)), to: (mixer_id, Port::Rgb(0)) });
    graph.edges.push(Edge { from: (branch_id, Port::Rgb(0)), to: (mixer_id, Port::Rgb(1)) });
    for e in downstream {
        graph.edges.push(Edge { from: (mixer_id, Port::Rgb(0)), to: e.to });
    }
    Ok(branch_id)
}

/// `color.add_outside` (`Alt+O`): insert an Outside node inverting `selected`'s key output.
pub fn add_outside(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
) -> CoreResult<ColorNodeId> {
    let sel = fallback_selected(graph, selected)?;
    add_serial(graph, Some(sel), ColorNodeKind::Outside { of: sel, corrector: Box::default() })
}

/// `color.add_splitter_combiner` (`Alt+Y`): insert Splitter, 3 Correctors, Combiner after `selected`.
pub fn add_splitter_combiner(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
) -> CoreResult<ColorNodeId> {
    let sel = fallback_selected(graph, selected)?;
    let p = node_pos(graph, sel);
    let downstream: Vec<Edge> = graph
        .edges
        .iter()
        .filter(|e| e.from.0 == sel && matches!(e.from.1, Port::Rgb(0)))
        .copied()
        .collect();
    graph.edges.retain(|e| !(e.from.0 == sel && matches!(e.from.1, Port::Rgb(0))));

    let splitter = make_node(graph, ColorNodeKind::Splitter, [p[0] + 160.0, p[1]]);
    let sid = splitter.id;
    graph.nodes.push(splitter);

    let mut ch_ids = [ColorNodeId::new(); 3];
    for (i, slot) in ch_ids.iter_mut().enumerate() {
        let c = make_node(
            graph,
            ColorNodeKind::Corrector(Box::default()),
            [p[0] + 320.0, p[1] + (i as f32 - 1.0) * 110.0],
        );
        *slot = c.id;
        graph.nodes.push(c);
    }
    let combiner = make_node(graph, ColorNodeKind::Combiner, [p[0] + 480.0, p[1]]);
    let cid = combiner.id;
    graph.nodes.push(combiner);

    graph.edges.push(Edge { from: (sel, Port::Rgb(0)), to: (sid, Port::Rgb(0)) });
    for (i, ch_id) in ch_ids.into_iter().enumerate() {
        let pi = i as u8;
        graph.edges.push(Edge { from: (sid, Port::Rgb(pi)), to: (ch_id, Port::Rgb(0)) });
        graph.edges.push(Edge { from: (ch_id, Port::Rgb(0)), to: (cid, Port::Rgb(pi)) });
    }
    for e in downstream {
        graph.edges.push(Edge { from: (cid, Port::Rgb(0)), to: e.to });
    }
    Ok(cid)
}

/// `color.add_serial_cpw/lpw/ppw/pcw` (`Alt+C/Q/G/B`): serial Corrector with one enabled Power Window.
pub fn add_serial_window(
    graph: &mut NodeGraph,
    selected: Option<ColorNodeId>,
    shape: WindowShape,
    name: &str,
) -> CoreResult<ColorNodeId> {
    let mut c = Corrector::default();
    c.windows.push(PowerWindow {
        name: name.to_owned(),
        enabled: true,
        shape,
        opacity: 1.0,
        invert: false,
        mask_mode: false,
        track: Vec::new(),
    });
    add_serial(graph, selected, ColorNodeKind::Corrector(Box::new(c)))
}

/// `color.toggle_node` (`Ctrl+D`).
pub fn toggle_node(graph: &mut NodeGraph, selected: Option<ColorNodeId>) -> CoreResult<bool> {
    let sel = fallback_selected(graph, selected)?;
    let node = graph
        .nodes
        .iter_mut()
        .find(|n| n.id == sel)
        .ok_or_else(|| CoreError::EditRejected("node not found".into()))?;
    if matches!(node.kind, ColorNodeKind::Source | ColorNodeKind::Output) {
        return Err(CoreError::EditRejected("Source and Output cannot be disabled".into()));
    }
    node.enabled = !node.enabled;
    Ok(node.enabled)
}

/// `color.toggle_all_nodes` (`Alt+D`): if any grade node is enabled, disable all; else enable all.
pub fn toggle_all_nodes(graph: &mut NodeGraph) -> bool {
    let any_on = graph
        .nodes
        .iter()
        .any(|n| !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output) && n.enabled);
    let target = !any_on;
    for n in &mut graph.nodes {
        if !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output) {
            n.enabled = target;
        }
    }
    target
}

/// `color.reset_node` (`Shift+Home`): reset node state to defaults, preserving connections & label.
pub fn reset_node(graph: &mut NodeGraph, selected: Option<ColorNodeId>) -> CoreResult<()> {
    let sel = fallback_selected(graph, selected)?;
    let node = graph
        .nodes
        .iter_mut()
        .find(|n| n.id == sel)
        .ok_or_else(|| CoreError::EditRejected("node not found".into()))?;
    match &mut node.kind {
        ColorNodeKind::Corrector(c) => **c = Corrector::default(),
        ColorNodeKind::Outside { corrector, .. } => **corrector = Corrector::default(),
        _ => {}
    }
    node.enabled = true;
    Ok(())
}

/// Delete a node, splicing its primary RGB input through to its downstream RGB edges.
pub fn delete_node(graph: &mut NodeGraph, selected: ColorNodeId) -> CoreResult<()> {
    let Some(node) = graph.node(selected) else {
        return Err(CoreError::EditRejected("node not found".into()));
    };
    if matches!(node.kind, ColorNodeKind::Source | ColorNodeKind::Output) {
        return Err(CoreError::EditRejected("cannot delete Source or Output node".into()));
    }
    let upstream = graph.edges.iter().find(|e| e.to == (selected, Port::Rgb(0))).map(|e| e.from);
    let downstream: Vec<Edge> = graph
        .edges
        .iter()
        .filter(|e| e.from.0 == selected && matches!(e.from.1, Port::Rgb(0)))
        .copied()
        .collect();
    graph.nodes.retain(|n| n.id != selected);
    graph.edges.retain(|e| e.from.0 != selected && e.to.0 != selected);
    if let Some(up) = upstream {
        for d in downstream {
            if !graph.edges.iter().any(|e| e.to == d.to) {
                graph.edges.push(Edge { from: up, to: d.to });
            }
        }
    }
    Ok(())
}

/// Connect two ports enforcing `SPEC_COLOR 5.3` typing (RGB->RGB, Key->Key, or Key->RGB),
/// single incoming edge per input port, and acyclicity.
pub fn connect_ports(
    graph: &mut NodeGraph,
    from: (ColorNodeId, Port),
    to: (ColorNodeId, Port),
) -> CoreResult<()> {
    if from.0 == to.0 {
        return Err(CoreError::EditRejected("cannot connect a node to itself".into()));
    }
    match (from.1, to.1) {
        (Port::Rgb(_), Port::Rgb(_))
        | (Port::Key(_), Port::Key(_))
        | (Port::Key(_), Port::Rgb(_)) => {}
        (Port::Rgb(_), Port::Key(_)) => {
            return Err(CoreError::EditRejected("RGB output cannot connect to a Key input".into()));
        }
    }
    let prev = graph.edges.clone();
    graph.edges.retain(|e| e.to != to);
    graph.edges.push(Edge { from, to });
    if graph.topo_order().is_none() {
        graph.edges = prev;
        return Err(CoreError::EditRejected("edge would create a cycle".into()));
    }
    Ok(())
}

/// Deterministic left-to-right column layout ("Cleanup Node Graph").
pub fn cleanup_layout(graph: &mut NodeGraph) {
    let Some(order) = graph.topo_order() else { return };
    let mut depth: Vec<(ColorNodeId, usize)> = Vec::new();
    for id in &order {
        let d = graph
            .edges
            .iter()
            .filter(|e| e.to.0 == *id)
            .filter_map(|e| depth.iter().find(|(pid, _)| *pid == e.from.0).map(|(_, pd)| pd + 1))
            .max()
            .unwrap_or(0);
        depth.push((*id, d));
    }
    let mut col_counts = std::collections::BTreeMap::<usize, usize>::new();
    for (id, d) in depth {
        let row = *col_counts.entry(d).or_insert(0);
        *col_counts.entry(d).or_insert(0) += 1;
        if let Some(n) = graph.nodes.iter_mut().find(|n| n.id == id) {
            n.position = [d as f32 * 180.0, row as f32 * 120.0];
        }
    }
}

/// Select previous/next node in topological order (`Alt+;` / `Alt+'`).
#[must_use]
pub fn step_selected_node(
    graph: &NodeGraph,
    current: Option<ColorNodeId>,
    delta: i32,
) -> Option<ColorNodeId> {
    let order: Vec<ColorNodeId> = graph
        .topo_order()?
        .into_iter()
        .filter(|id| {
            graph
                .node(*id)
                .is_some_and(|n| !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output))
        })
        .collect();
    if order.is_empty() {
        return None;
    }
    let cur = current.and_then(|id| order.iter().position(|x| *x == id)).unwrap_or(0);
    let next = (cur as i32 + delta).rem_euclid(order.len() as i32) as usize;
    Some(order[next])
}

// ---------------------------------------------------------------------------
// M5-09 Grade management (`SPEC_COLOR_PAGE.md` §5, §10)
// ---------------------------------------------------------------------------

/// Copy the full `Grade` belonging to `owner` (if present).
#[must_use]
pub fn copy_grade(project: &Project, owner: &GradeOwner) -> Option<Grade> {
    project.grades.iter().find(|(o, _)| o == owner).map(|(_, g)| g.clone())
}

/// Paste a cloned `Grade` onto `dst_owner`, preserving `dst_owner`'s `GradeId` if any.
pub fn paste_grade(project: &mut Project, dst_owner: GradeOwner, mut grade: Grade) {
    if let GradeOwner::Clip(cid) = dst_owner {
        mark_clip_graded(project, cid, true);
    }
    if let Some((_, existing)) = project.grades.iter_mut().find(|(o, _)| *o == dst_owner) {
        grade.id = existing.id;
        *existing = grade;
    } else {
        grade.id = GradeId::new();
        project.grades.push((dst_owner, grade));
    }
}

/// Append `src_graph` as a `Compound` node before `Output` on `dst_owner`.
pub fn append_grade(
    project: &mut Project,
    dst_owner: GradeOwner,
    src_graph: &NodeGraph,
    label: &str,
) -> CoreResult<ColorNodeId> {
    let g = ensure_grade_graph_mut(project, dst_owner);
    let snap = crate::gallery::GradeSnapshot {
        label: label.to_owned(),
        source_frame: 0,
        primary_graph: src_graph.clone(),
        all_grades: Vec::new(),
    };
    crate::gallery::apply_grade_to_graph(g, &snap, crate::gallery::ApplyGradeMode::Append)?
        .ok_or_else(|| CoreError::EditRejected("append did not create a Compound node".into()))
}

/// Ripple `src_clip`'s active grade onto all `target_clips` (skipping `src_clip` itself).
pub fn ripple_grade_to_clips(
    project: &mut Project,
    src_clip: ClipId,
    target_clips: &[ClipId],
) -> CoreResult<usize> {
    let src_g = copy_grade(project, &GradeOwner::Clip(src_clip))
        .ok_or_else(|| CoreError::NotFound(format!("source clip grade {src_clip:?}")))?;
    let mut n = 0usize;
    for &cid in target_clips {
        if cid == src_clip {
            continue;
        }
        paste_grade(project, GradeOwner::Clip(cid), src_g.clone());
        n += 1;
    }
    Ok(n)
}

/// Create a new local version cloned from the active version and select it.
pub fn add_local_version(
    project: &mut Project,
    owner: GradeOwner,
    name: impl Into<String>,
) -> CoreResult<usize> {
    let _ = ensure_grade_graph_mut(project, owner.clone());
    let (_, g) = project
        .grades
        .iter_mut()
        .find(|(o, _)| *o == owner)
        .ok_or_else(|| CoreError::NotFound("grade owner".into()))?;
    let cur = g
        .versions
        .get(g.active_version)
        .or_else(|| g.versions.first())
        .map(|(_, ng)| ng.clone())
        .unwrap_or_else(NodeGraph::default_clip_graph);
    g.versions.push((name.into(), cur));
    g.active_version = g.versions.len() - 1;
    Ok(g.active_version)
}

/// Switch active local version on `owner`.
pub fn switch_version(project: &mut Project, owner: &GradeOwner, index: usize) -> CoreResult<()> {
    let (_, g) = project
        .grades
        .iter_mut()
        .find(|(o, _)| o == owner)
        .ok_or_else(|| CoreError::NotFound("grade owner".into()))?;
    if index >= g.versions.len() {
        return Err(CoreError::EditRejected(format!("version index {index} out of range")));
    }
    g.active_version = index;
    Ok(())
}

/// Delete a local version (refuses deleting the last remaining version).
pub fn delete_version(project: &mut Project, owner: &GradeOwner, index: usize) -> CoreResult<()> {
    let (_, g) = project
        .grades
        .iter_mut()
        .find(|(o, _)| o == owner)
        .ok_or_else(|| CoreError::NotFound("grade owner".into()))?;
    if g.versions.len() <= 1 {
        return Err(CoreError::EditRejected("cannot delete the only grade version".into()));
    }
    if index >= g.versions.len() {
        return Err(CoreError::EditRejected(format!("version index {index} out of range")));
    }
    g.versions.remove(index);
    g.active_version = g.active_version.min(g.versions.len() - 1);
    Ok(())
}

/// Propagate a remote grade version to every timeline clip referencing `media_id`.
pub fn apply_remote_version_for_media(
    project: &mut Project,
    media_id: crate::ids::MediaId,
    grade: &Grade,
) -> usize {
    let targets: Vec<ClipId> = project
        .timelines
        .iter()
        .flat_map(|tl| &tl.video_tracks)
        .flat_map(|tr| &tr.clips)
        .filter(|c| matches!(c.source, crate::timeline::ClipSource::Media(m) if m == media_id))
        .map(|c| c.id)
        .collect();
    for &cid in &targets {
        paste_grade(project, GradeOwner::Clip(cid), grade.clone());
    }
    targets.len()
}

/// Assign a list of clips to a Color group (enabling Pre-Clip / Post-Clip group grades).
pub fn assign_clip_group(project: &mut Project, clip_ids: &[ClipId], group_name: &str) -> usize {
    let mut n = 0usize;
    for tl in &mut project.timelines {
        for tr in &mut tl.video_tracks {
            for c in &mut tr.clips {
                if clip_ids.contains(&c.id) {
                    group_name.clone_into(&mut c.color_group);
                    n += 1;
                }
            }
        }
    }
    n
}

/// Ensure and return the Pre-Clip grade graph for `group_name`.
pub fn ensure_group_pre_clip<'a>(project: &'a mut Project, group_name: &str) -> &'a mut NodeGraph {
    ensure_grade_graph_mut(project, GradeOwner::PreClipGroup(group_name.to_owned()))
}

/// Ensure and return the Post-Clip grade graph for `group_name`.
pub fn ensure_group_post_clip<'a>(project: &'a mut Project, group_name: &str) -> &'a mut NodeGraph {
    ensure_grade_graph_mut(project, GradeOwner::PostClipGroup(group_name.to_owned()))
}

/// Promote a `Corrector` node to a project-wide shared node, returning its `GradeId`.
/// All `ColorNodeKind::Shared { shared }` instances reference this single backing `Grade`.
pub fn save_as_shared_node(
    project: &mut Project,
    owner: &GradeOwner,
    node_id: ColorNodeId,
) -> CoreResult<GradeId> {
    let corr = {
        let g = grade_graph(project, owner).ok_or_else(|| CoreError::NotFound("grade".into()))?;
        let n = g.node(node_id).ok_or_else(|| CoreError::NotFound("node".into()))?;
        match &n.kind {
            ColorNodeKind::Corrector(c) => (**c).clone(),
            ColorNodeKind::Outside { corrector, .. } => (**corrector).clone(),
            _ => {
                return Err(CoreError::EditRejected(
                    "only Corrector/Outside nodes can be saved as Shared".into(),
                ));
            }
        }
    };
    let shared_id = GradeId::new();
    let shared_graph = NodeGraph {
        nodes: vec![
            ColorNode {
                id: ColorNodeId::new(),
                label_number: 0,
                label: "Source".into(),
                enabled: true,
                position: [0.0, 0.0],
                kind: ColorNodeKind::Source,
            },
            ColorNode {
                id: ColorNodeId::new(),
                label_number: 1,
                label: "Shared".into(),
                enabled: true,
                position: [200.0, 0.0],
                kind: ColorNodeKind::Corrector(Box::new(corr)),
            },
            ColorNode {
                id: ColorNodeId::new(),
                label_number: 0,
                label: "Output".into(),
                enabled: true,
                position: [400.0, 0.0],
                kind: ColorNodeKind::Output,
            },
        ],
        edges: Vec::new(),
    };
    project.grades.push((
        GradeOwner::PreClipGroup(format!("__shared_{shared_id:?}")),
        Grade {
            id: shared_id,
            versions: vec![("Shared".into(), shared_graph)],
            active_version: 0,
            bypass: true,
        },
    ));
    let g_mut = ensure_grade_graph_mut(project, owner.clone());
    if let Some(n) = g_mut.nodes.iter_mut().find(|n| n.id == node_id) {
        n.kind = ColorNodeKind::Shared { shared: shared_id };
    }
    Ok(shared_id)
}

/// Edit a shared node's backing `Corrector`; returns the number of referencing `Shared` instances.
/// Wrap in a single `UndoStack` snapshot so editing propagates & undoes atomically in one step.
pub fn edit_shared_node(
    project: &mut Project,
    shared_id: GradeId,
    mut f: impl FnMut(&mut Corrector),
) -> CoreResult<usize> {
    let (_, backing) = project
        .grades
        .iter_mut()
        .find(|(_, g)| g.id == shared_id)
        .ok_or_else(|| CoreError::NotFound(format!("shared grade {shared_id:?}")))?;
    let active = backing.active_version.min(backing.versions.len().saturating_sub(1));
    let (_, ng) = backing
        .versions
        .get_mut(active)
        .ok_or_else(|| CoreError::EditRejected("shared grade has no versions".into()))?;
    let mut updated = false;
    for node in &mut ng.nodes {
        if let ColorNodeKind::Corrector(c) = &mut node.kind {
            f(c);
            updated = true;
            break;
        }
    }
    if !updated {
        return Err(CoreError::EditRejected("shared grade lacks a Corrector node".into()));
    }
    let users = project
        .grades
        .iter()
        .flat_map(|(_, g)| g.versions.iter())
        .flat_map(|(_, g)| g.nodes.iter())
        .filter(|n| matches!(n.kind, ColorNodeKind::Shared { shared } if shared == shared_id))
        .count();
    Ok(users)
}

/// Reset a grade owner back to a single neutral default clip graph.
pub fn reset_grade(project: &mut Project, owner: GradeOwner) {
    let g = ensure_grade_graph_mut(project, owner);
    *g = NodeGraph::default_clip_graph();
}

/// ColorTrace (`SPEC_COLOR 10`): copy grades between timelines by matching source `MediaId`.
pub fn color_trace(project: &mut Project, src_tl: TimelineId, dst_tl: TimelineId) -> usize {
    let src_map: Vec<(crate::ids::MediaId, Grade)> = project
        .timeline(src_tl)
        .into_iter()
        .flat_map(|tl| &tl.video_tracks)
        .flat_map(|tr| &tr.clips)
        .filter_map(|c| {
            let crate::timeline::ClipSource::Media(mid) = c.source else { return None };
            let g = copy_grade(project, &GradeOwner::Clip(c.id))?;
            Some((mid, g))
        })
        .collect();
    let dst_pairs: Vec<(ClipId, crate::ids::MediaId)> = project
        .timeline(dst_tl)
        .into_iter()
        .flat_map(|tl| &tl.video_tracks)
        .flat_map(|tr| &tr.clips)
        .filter_map(|c| match c.source {
            crate::timeline::ClipSource::Media(mid) => Some((c.id, mid)),
            _ => None,
        })
        .collect();
    let mut copied = 0usize;
    for (dst_cid, mid) in dst_pairs {
        if let Some((_, g)) = src_map.iter().find(|(m, _)| *m == mid) {
            paste_grade(project, GradeOwner::Clip(dst_cid), g.clone());
            copied += 1;
        }
    }
    copied
}

fn mark_clip_graded(project: &mut Project, clip_id: ClipId, val: bool) {
    for tl in &mut project.timelines {
        for tr in &mut tl.video_tracks {
            if let Some(c) = tr.clips.iter_mut().find(|c| c.id == clip_id) {
                c.has_grade = val;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_management_all_ops_and_shared_node_one_undo_step() -> CoreResult<()> {
        use crate::command::{Command, UndoStack};
        use crate::ids::MediaId;
        use crate::time::{FrameRange, Rational};
        use crate::timeline::{Clip, ClipSource, Timeline};

        #[derive(Debug)]
        struct SnapshotCmd {
            label: &'static str,
            before: Vec<(GradeOwner, Grade)>,
            after: Vec<(GradeOwner, Grade)>,
        }
        impl Command for SnapshotCmd {
            fn label(&self) -> String {
                self.label.to_owned()
            }
            fn apply(&mut self, p: &mut Project) -> CoreResult<()> {
                p.grades.clone_from(&self.after);
                Ok(())
            }
            fn revert(&mut self, p: &mut Project) -> CoreResult<()> {
                p.grades.clone_from(&self.before);
                Ok(())
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }

        let mut p = Project::new("gm");
        let media = MediaId::new();
        let mut tl1 = Timeline::new("TL1", Rational::FPS_24);
        let mut tl2 = Timeline::new("TL2", Rational::FPS_24);
        let c1 = Clip::new("a", ClipSource::Media(media), FrameRange::new(0, 24));
        let c2 = Clip::new("b", ClipSource::Media(media), FrameRange::new(24, 48));
        let c3 = Clip::new("c", ClipSource::Media(media), FrameRange::new(0, 24));
        let (id1, id2, id3) = (c1.id, c2.id, c3.id);
        tl1.video_tracks[0].insert_clip(c1)?;
        tl1.video_tracks[0].insert_clip(c2)?;
        tl2.video_tracks[0].insert_clip(c3)?;
        let (t1, t2) = (tl1.id, tl2.id);
        p.timelines.push(tl1);
        p.timelines.push(tl2);

        // Local versions
        let o1 = GradeOwner::Clip(id1);
        let v2 = add_local_version(&mut p, o1.clone(), "Cool")?;
        assert_eq!(v2, 1);
        switch_version(&mut p, &o1, 0)?;
        delete_version(&mut p, &o1, 1)?;
        assert!(delete_version(&mut p, &o1, 0).is_err());

        // Copy / paste / ripple / append
        let g1 = ensure_grade_graph_mut(&mut p, o1.clone());
        let n1 = g1.nodes[1].id;
        if let ColorNodeKind::Corrector(ref mut c) = g1.nodes[1].kind {
            c.primaries.gain.r = 1.25;
        }
        let copied = copy_grade(&p, &o1).ok_or_else(|| CoreError::NotFound("c1".into()))?;
        paste_grade(&mut p, GradeOwner::Clip(id2), copied.clone());
        assert_eq!(ripple_grade_to_clips(&mut p, id1, &[id1, id2])?, 1);
        let snap_graph = copied.versions[0].1.clone();
        let _ = append_grade(&mut p, GradeOwner::Clip(id2), &snap_graph, "Extra")?;
        assert!(grade_graph(&p, &GradeOwner::Clip(id2)).is_some_and(|ng| {
            ng.nodes.iter().any(|n| matches!(n.kind, ColorNodeKind::Compound { .. }))
        }));

        // Groups pre/post clip
        assert_eq!(assign_clip_group(&mut p, &[id1, id2], "DayExt"), 2);
        let _ = ensure_group_pre_clip(&mut p, "DayExt");
        let _ = ensure_group_post_clip(&mut p, "DayExt");

        // Remote version & ColorTrace
        assert_eq!(apply_remote_version_for_media(&mut p, media, &copied), 3);
        reset_grade(&mut p, GradeOwner::Clip(id3));
        assert_eq!(color_trace(&mut p, t1, t2), 1);

        // Shared node edit propagates to all users in one undo step
        let shared_id = save_as_shared_node(&mut p, &o1, n1)?;
        let g2 = ensure_grade_graph_mut(&mut p, GradeOwner::Clip(id2));
        g2.nodes[1].kind = ColorNodeKind::Shared { shared: shared_id };

        let mut undo = UndoStack::default();
        let before = p.grades.clone();
        let users = edit_shared_node(&mut p, shared_id, |c| {
            c.primaries.saturation = 77.0;
        })?;
        assert_eq!(users, 2);
        let after = p.grades.clone();
        undo.execute(&mut p, Box::new(SnapshotCmd { label: "Edit Shared", before, after }))?;
        assert!(undo.can_undo());
        let sat_after = p.grades.iter().find(|(_, g)| g.id == shared_id).and_then(|(_, g)| {
            g.versions[0].1.nodes.iter().find_map(|n| match &n.kind {
                ColorNodeKind::Corrector(c) => Some(c.primaries.saturation),
                _ => None,
            })
        });
        assert_eq!(sat_after, Some(77.0));
        let _ = undo.undo(&mut p)?;
        assert!(!undo.can_undo());
        let sat_undone = p.grades.iter().find(|(_, g)| g.id == shared_id).and_then(|(_, g)| {
            g.versions[0].1.nodes.iter().find_map(|n| match &n.kind {
                ColorNodeKind::Corrector(c) => Some(c.primaries.saturation),
                _ => None,
            })
        });
        assert_eq!(sat_undone, Some(50.0));
        Ok(())
    }

    #[test]
    fn all_spec_color_5_4_ops_keep_graph_acyclic() -> CoreResult<()> {
        let mut g = NodeGraph::default_clip_graph();
        let n1 = g.nodes[1].id;
        let n2 = add_serial(&mut g, Some(n1), ColorNodeKind::Corrector(Box::default()))?;
        let _n3 = add_serial_before(&mut g, Some(n2))?;
        let n4 = append_node(&mut g)?;
        let _n5 = add_parallel_or_layer(&mut g, Some(n2), false)?;
        let _n6 = add_parallel_or_layer(&mut g, Some(n4), true)?;
        let _n7 = add_outside(&mut g, Some(n2))?;
        let _n8 = add_splitter_combiner(&mut g, Some(n4))?;
        let _n9 = add_serial_window(
            &mut g,
            Some(n1),
            WindowShape::Circle {
                center: [0.5, 0.5],
                size: [0.25, 0.25],
                rotate_deg: 0.0,
                soft_inside: 0.05,
                soft_outside: 0.05,
            },
            "Circle",
        )?;
        assert!(g.topo_order().is_some());
        assert!(!toggle_node(&mut g, Some(n1))?);
        assert!(!toggle_all_nodes(&mut g));
        assert!(toggle_all_nodes(&mut g));
        reset_node(&mut g, Some(n1))?;
        cleanup_layout(&mut g);
        Ok(())
    }

    #[test]
    fn connect_rejects_rgb_to_key_and_cycles() -> CoreResult<()> {
        let mut g = NodeGraph::default_clip_graph();
        let n1 = g.nodes[1].id;
        let n2 = add_serial(&mut g, Some(n1), ColorNodeKind::Corrector(Box::default()))?;
        assert!(connect_ports(&mut g, (n1, Port::Rgb(0)), (n2, Port::Key(0))).is_err());
        assert!(connect_ports(&mut g, (n2, Port::Rgb(0)), (n1, Port::Rgb(0))).is_err());
        assert!(connect_ports(&mut g, (n1, Port::Key(0)), (n2, Port::Rgb(0))).is_ok());
        Ok(())
    }
}
