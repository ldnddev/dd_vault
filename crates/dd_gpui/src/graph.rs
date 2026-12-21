//! Desktop note graph: positions, pan, zoom, and click hit testing.
//!
//! Drawing lives in the shell. This module is the part that can be tested
//! without a window.

use dd_vault_core::{GraphEdge, GraphNode, NoteGraph};

pub const NODE_RADIUS: f32 = 18.0;

/// One link, already in screen pixels, from the center of one node to another.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphSegment {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

#[derive(Clone, Debug)]
pub struct GraphPaint {
    pub nodes: Vec<(String, String, f32, f32)>,
    /// Lines for links whose both ends are among the painted nodes.
    pub edges: Vec<GraphSegment>,
    pub zoom: f32,
    pub empty: bool,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphFilter {
    pub local: bool,
    pub anchor: String,
    pub folder: String,
    pub tag: String,
}

impl Default for GraphFilter {
    fn default() -> Self {
        Self {
            local: false,
            anchor: String::new(),
            folder: String::new(),
            tag: String::new(),
        }
    }
}

impl GraphFilter {
    pub fn caption(&self) -> String {
        let scope = if self.local { "local" } else { "all notes" };
        let folder = if self.folder.is_empty() {
            "any folder"
        } else {
            self.folder.as_str()
        };
        let tag = if self.tag.is_empty() {
            "any tag"
        } else {
            self.tag.as_str()
        };
        format!("{scope}    folder: {folder}    tag: {tag}    L local    f folder    t tag")
    }
}

/// Keep nodes that match every active filter. Tag hubs are not added.
pub fn apply_filter(graph: &NoteGraph, filter: &GraphFilter) -> NoteGraph {
    let mut keep: std::collections::HashSet<String> =
        graph.nodes.iter().map(|node| node.path.clone()).collect();
    if filter.local {
        let mut near = std::collections::HashSet::new();
        if !filter.anchor.is_empty() {
            near.insert(filter.anchor.clone());
        }
        for edge in &graph.edges {
            if edge.src == filter.anchor {
                near.insert(edge.dst.clone());
            }
            if edge.dst == filter.anchor {
                near.insert(edge.src.clone());
            }
        }
        keep = near;
    }
    if !filter.folder.is_empty() {
        keep.retain(|path| {
            graph
                .nodes
                .iter()
                .any(|node| node.path == *path && node.folder == filter.folder)
        });
    }
    if !filter.tag.is_empty() {
        keep.retain(|path| {
            graph.nodes.iter().any(|node| {
                node.path == *path && node.tags.iter().any(|tag| tag == &filter.tag)
            })
        });
    }
    NoteGraph {
        nodes: graph
            .nodes
            .iter()
            .filter(|node| keep.contains(&node.path))
            .cloned()
            .collect(),
        edges: graph
            .edges
            .iter()
            .filter(|edge| keep.contains(&edge.src) && keep.contains(&edge.dst))
            .cloned()
            .collect(),
    }
}

pub fn folder_choices(graph: &NoteGraph) -> Vec<String> {
    let mut folders: Vec<String> = graph
        .nodes
        .iter()
        .map(|node| node.folder.clone())
        .filter(|folder| !folder.is_empty())
        .collect();
    folders.sort();
    folders.dedup();
    folders
}

pub fn tag_choices(graph: &NoteGraph) -> Vec<String> {
    let mut tags: Vec<String> = graph
        .nodes
        .iter()
        .flat_map(|node| node.tags.clone())
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

/// Empty, then each choice, then empty again.
pub fn cycle_choice(current: &str, choices: &[String]) -> String {
    if choices.is_empty() {
        return String::new();
    }
    if current.is_empty() {
        return choices[0].clone();
    }
    match choices.iter().position(|choice| choice == current) {
        Some(index) if index + 1 < choices.len() => choices[index + 1].clone(),
        _ => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedNode {
    pub path: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphBoard {
    pub nodes: Vec<PlacedNode>,
    pub edges: Vec<GraphEdge>,
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl GraphBoard {
    pub fn from_graph(graph: &NoteGraph) -> Self {
        let count = graph.nodes.len();
        let radius = if count <= 1 {
            0.0
        } else {
            80.0 + (count as f32).sqrt() * 36.0
        };
        let nodes = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| place_node(node, index, count, radius))
            .collect();
        Self {
            nodes,
            edges: graph.edges.clone(),
            pan_x: 480.0,
            pan_y: 300.0,
            zoom: 1.0,
        }
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.pan_x += dx;
        self.pan_y += dy;
    }

    /// Zoom around a screen point. The world point under that pixel stays put.
    pub fn zoom_at(&mut self, factor: f32, sx: f32, sy: f32) {
        let (world_x, world_y) = self.screen_to_world(sx, sy);
        self.zoom = (self.zoom * factor).clamp(0.25, 4.0);
        self.pan_x = sx - world_x * self.zoom;
        self.pan_y = sy - world_y * self.zoom;
    }

    pub fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        (
            (sx - self.pan_x) / self.zoom,
            (sy - self.pan_y) / self.zoom,
        )
    }

    pub fn world_to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom + self.pan_x, y * self.zoom + self.pan_y)
    }

    pub fn node_at(&self, sx: f32, sy: f32) -> Option<&str> {
        let radius = NODE_RADIUS * self.zoom;
        let mut best: Option<(f32, usize)> = None;
        for (index, node) in self.nodes.iter().enumerate() {
            let (x, y) = self.world_to_screen(node.x, node.y);
            let distance = (x - sx).hypot(y - sy);
            if distance <= radius && best.is_none_or(|(so_far, _)| distance < so_far) {
                best = Some((distance, index));
            }
        }
        best.map(|(_, index)| self.nodes[index].path.as_str())
    }

    pub fn paint(&self, caption: &str) -> GraphPaint {
        let nodes: Vec<(String, String, f32, f32)> = self
            .screen_nodes()
            .into_iter()
            .map(|(path, title, x, y)| (path.to_string(), title.to_string(), x, y))
            .collect();
        GraphPaint {
            edges: screen_edges(&self.edges, &nodes),
            nodes,
            zoom: self.zoom,
            empty: self.nodes.is_empty(),
            caption: caption.to_string(),
        }
    }

    pub fn screen_nodes(&self) -> Vec<(&str, &str, f32, f32)> {
        self.nodes
            .iter()
            .map(|node| {
                let (x, y) = self.world_to_screen(node.x, node.y);
                (node.path.as_str(), node.title.as_str(), x, y)
            })
            .collect()
    }
}

fn screen_edges(edges: &[GraphEdge], nodes: &[(String, String, f32, f32)]) -> Vec<GraphSegment> {
    let mut at = std::collections::HashMap::new();
    for (path, _, x, y) in nodes {
        at.insert(path.as_str(), (*x, *y));
    }
    edges
        .iter()
        .filter_map(|edge| {
            let (x1, y1) = *at.get(edge.src.as_str())?;
            let (x2, y2) = *at.get(edge.dst.as_str())?;
            Some(GraphSegment { x1, y1, x2, y2 })
        })
        .collect()
}

fn place_node(node: &GraphNode, index: usize, count: usize, radius: f32) -> PlacedNode {
    let (x, y) = if count <= 1 {
        (0.0, 0.0)
    } else {
        let angle = index as f32 / count as f32 * std::f32::consts::TAU;
        (angle.cos() * radius, angle.sin() * radius)
    };
    PlacedNode {
        path: node.path.clone(),
        title: node.title.clone(),
        x,
        y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(count: usize) -> NoteGraph {
        NoteGraph {
            nodes: (0..count)
                .map(|index| GraphNode {
                    path: format!("notes/{index}.md"),
                    title: format!("Note {index}"),
                    folder: "notes".into(),
                    tags: Vec::new(),
                })
                .collect(),
            edges: Vec::new(),
        }
    }

    #[test]
    fn every_node_is_placed_and_an_empty_graph_has_none() {
        let board = GraphBoard::from_graph(&sample(56));
        assert_eq!(board.nodes.len(), 56);
        assert_eq!(board.screen_nodes().len(), 56);
        assert!(board.nodes.iter().all(|node| node.x.is_finite() && node.y.is_finite()));
        let paths: std::collections::HashSet<_> = board.nodes.iter().map(|node| node.path.as_str()).collect();
        assert_eq!(paths.len(), 56);
        let empty = GraphBoard::from_graph(&sample(0));
        assert!(empty.nodes.is_empty());
        assert!(empty.node_at(0.0, 0.0).is_none());
        assert!(empty.screen_nodes().is_empty());
    }

    #[test]
    fn click_opens_the_node_under_the_pointer() {
        let mut board = GraphBoard::from_graph(&sample(3));
        let (path, _, x, y) = board.screen_nodes()[0];
        let path = path.to_string();
        assert_eq!(board.node_at(x, y), Some(path.as_str()));
        assert!(board.node_at(x + NODE_RADIUS + 4.0, y).is_none());
        board.pan(50.0, -20.0);
        assert!(board.node_at(x, y).is_none());
        assert_eq!(board.node_at(x + 50.0, y - 20.0), Some(path.as_str()));
    }

    #[test]
    fn zoom_keeps_the_node_under_the_cursor() {
        let mut board = GraphBoard::from_graph(&sample(2));
        let (path, _, x, y) = board.screen_nodes()[1];
        let path = path.to_string();
        board.zoom_at(2.0, x, y);
        assert!((board.zoom - 2.0).abs() < 0.001);
        assert_eq!(board.node_at(x, y), Some(path.as_str()));
    }

    fn linked() -> NoteGraph {
        NoteGraph {
            nodes: vec![
                GraphNode {
                    path: "notes/a.md".into(),
                    title: "A".into(),
                    folder: "notes".into(),
                    tags: vec!["alpha".into()],
                },
                GraphNode {
                    path: "projects/b.md".into(),
                    title: "B".into(),
                    folder: "projects".into(),
                    tags: vec!["dd-airraid".into()],
                },
                GraphNode {
                    path: "projects/c.md".into(),
                    title: "C".into(),
                    folder: "projects".into(),
                    tags: vec!["dd-airraid".into(), "alpha".into()],
                },
            ],
            edges: vec![
                GraphEdge {
                    src: "notes/a.md".into(),
                    dst: "projects/b.md".into(),
                    count: 1,
                },
            ],
        }
    }

    #[test]
    fn filters_narrow_by_tag_folder_and_local_neighbors() {
        let graph = linked();
        let all = apply_filter(&graph, &GraphFilter::default());
        assert_eq!(all.nodes.len(), 3);
        let tagged = apply_filter(
            &graph,
            &GraphFilter {
                tag: "dd-airraid".into(),
                ..GraphFilter::default()
            },
        );
        let paths: Vec<_> = tagged.nodes.iter().map(|node| node.path.as_str()).collect();
        assert_eq!(paths, vec!["projects/b.md", "projects/c.md"]);
        let folder = apply_filter(
            &graph,
            &GraphFilter {
                folder: "notes".into(),
                ..GraphFilter::default()
            },
        );
        assert_eq!(folder.nodes.len(), 1);
        assert_eq!(folder.nodes[0].path, "notes/a.md");
        let local = apply_filter(
            &graph,
            &GraphFilter {
                local: true,
                anchor: "notes/a.md".into(),
                ..GraphFilter::default()
            },
        );
        let near: Vec<_> = local.nodes.iter().map(|node| node.path.as_str()).collect();
        assert_eq!(near, vec!["notes/a.md", "projects/b.md"]);
        assert!(local.edges.iter().all(|edge| edge.src != "projects/c.md"));
        let none = apply_filter(
            &graph,
            &GraphFilter {
                local: true,
                anchor: String::new(),
                tag: "missing".into(),
                ..GraphFilter::default()
            },
        );
        let board = GraphBoard::from_graph(&none);
        assert!(board.nodes.is_empty());
        assert!(board.node_at(10.0, 10.0).is_none());
        assert_eq!(
            cycle_choice("", &folder_choices(&graph)),
            "notes"
        );
        assert_eq!(cycle_choice("notes", &folder_choices(&graph)), "projects");
        assert_eq!(cycle_choice("projects", &folder_choices(&graph)), "");
    }

    fn segment_matches(segment: &GraphSegment, a: (f32, f32), b: (f32, f32)) -> bool {
        let forward = (segment.x1, segment.y1) == a && (segment.x2, segment.y2) == b;
        let backward = (segment.x1, segment.y1) == b && (segment.x2, segment.y2) == a;
        forward || backward
    }

    #[test]
    fn edge_lines_follow_node_centers_and_hide_when_an_end_is_gone() {
        let graph = linked();
        let mut board = GraphBoard::from_graph(&graph);
        let paint = board.paint("");
        assert_eq!(paint.edges.len(), 1);
        let centers: std::collections::HashMap<_, _> = paint
            .nodes
            .iter()
            .map(|(path, _, x, y)| (path.as_str(), (*x, *y)))
            .collect();
        assert!(segment_matches(
            &paint.edges[0],
            centers["notes/a.md"],
            centers["projects/b.md"],
        ));
        board.pan(30.0, -12.0);
        board.zoom_at(2.0, centers["notes/a.md"].0, centers["notes/a.md"].1);
        let moved = board.paint("");
        let moved_centers: std::collections::HashMap<_, _> = moved
            .nodes
            .iter()
            .map(|(path, _, x, y)| (path.as_str(), (*x, *y)))
            .collect();
        assert!(segment_matches(
            &moved.edges[0],
            moved_centers["notes/a.md"],
            moved_centers["projects/b.md"],
        ));
        let only_alpha = apply_filter(
            &graph,
            &GraphFilter {
                tag: "alpha".into(),
                ..GraphFilter::default()
            },
        );
        let hidden = GraphBoard::from_graph(&only_alpha).paint("");
        assert!(hidden.edges.is_empty(), "{:?}", hidden.edges);
        assert!(hidden.nodes.iter().all(|node| node.0 != "projects/b.md"));
        let empty = GraphBoard::from_graph(&sample(0)).paint("");
        assert!(empty.empty);
        assert!(empty.nodes.is_empty());
        assert!(empty.edges.is_empty());
    }
}
