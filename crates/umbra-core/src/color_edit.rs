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

#[cfg(test)]
mod tests {
    use super::*;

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
