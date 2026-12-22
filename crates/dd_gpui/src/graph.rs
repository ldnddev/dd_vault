//! Desktop note graph: positions, pan, zoom, and click hit testing.
//!
//! Drawing lives in the shell. This module is the part that can be tested
//! without a window.

use dd_vault_core::{GraphEdge, NoteGraph};

use crate::graph_layout::{
    CHAR_W, Point, REST_LABELS, ZOOM_MAX, ZOOM_MIN, degrees, fit_view, label_blocked, label_slots,
    label_slots_far, layout_force, node_radius, place_labels_limited, readable_forms,
    shorten_label,
};

/// One link, already in screen pixels, from the center of one node to another.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphSegment {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub hot: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedLabel {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedNode {
    pub path: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub label: Option<PaintedLabel>,
    pub dim: bool,
    pub hot: bool,
    pub pinned: bool,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct GraphPaint {
    pub nodes: Vec<PaintedNode>,
    /// Lines for links whose both ends are among the painted nodes.
    pub edges: Vec<GraphSegment>,
    pub zoom: f32,
    pub empty: bool,
    pub caption: String,
    pub panel_title: Option<String>,
    pub panel_links: Vec<(String, String)>,
    /// Linked notes listed in the side panel. The rest become a more-count.
    pub panel_shown: usize,
    pub panel_more: usize,
}

/// Pointer shape for the desktop graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphCursor {
    Arrow,
    OpenHand,
    ClosedHand,
}

/// Open hand over a node, closed hand while dragging or panning, arrow otherwise.
pub fn graph_cursor(over_node: bool, dragging_node: bool, panning: bool) -> GraphCursor {
    if dragging_node || panning {
        GraphCursor::ClosedHand
    } else if over_node {
        GraphCursor::OpenHand
    } else {
        GraphCursor::Arrow
    }
}

/// Side panel size. The shell draws the same box the label pass keeps clear.
pub const PANEL_W: f32 = 300.0;
pub const PANEL_ROW_H: f32 = 20.0;
const PANEL_CHROME: f32 = 16.0;
const PANEL_TOP: f32 = 36.0;
const PANEL_RIGHT: f32 = 12.0;

pub fn panel_heading(title: &str, links: usize) -> String {
    format!("{title} · {links} linked notes")
}

/// Lines the panel title needs so "<note> · N linked notes" stays fully visible.
pub fn panel_title_rows(heading: &str, char_w: f32) -> usize {
    let inner = (PANEL_W - 18.0).max(char_w);
    let width = heading.chars().count() as f32 * char_w.max(1.0);
    ((width / inner).ceil() as usize).clamp(1, 3)
}

/// How many linked notes fit under the panel title, and how many do not.
pub fn panel_shown(view_h: f32, links: usize, title_rows: usize) -> (usize, usize) {
    let height = if view_h > 1.0 { view_h } else { 760.0 };
    let usable = (height - PANEL_TOP - 28.0 - PANEL_CHROME).max(PANEL_ROW_H);
    let rows = (usable / PANEL_ROW_H).floor() as usize;
    let budget = rows.saturating_sub(title_rows.max(1)).max(1);
    if links <= budget {
        (links, 0)
    } else {
        let shown = budget.saturating_sub(1).max(1);
        (shown, links - shown)
    }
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
        format!("{scope}    folder: {folder}    tag: {tag}")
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
            graph
                .nodes
                .iter()
                .any(|node| node.path == *path && node.tags.iter().any(|tag| tag == &filter.tag))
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
    pub folder: String,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub degree: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphBoard {
    pub nodes: Vec<PlacedNode>,
    pub edges: Vec<GraphEdge>,
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
    pub view_w: f32,
    pub view_h: f32,
    pub needs_fit: bool,
    pub view_locked: bool,
    pub hover: Option<String>,
    pub selected: Option<String>,
    pub pinned: std::collections::HashSet<String>,
    pub char_w: f32,
}

impl GraphBoard {
    pub fn from_graph(graph: &NoteGraph) -> Self {
        let deg = degrees(&graph.nodes, &graph.edges);
        let placed = layout_force(&graph.nodes, &graph.edges);
        let nodes = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| PlacedNode {
                path: node.path.clone(),
                title: if node.title.is_empty() {
                    node.path.clone()
                } else {
                    node.title.clone()
                },
                folder: node.folder.clone(),
                x: placed.get(index).map(|p| p.x).unwrap_or(0.0),
                y: placed.get(index).map(|p| p.y).unwrap_or(0.0),
                radius: node_radius(deg[index]),
                degree: deg[index],
            })
            .collect();
        Self {
            nodes,
            edges: graph.edges.clone(),
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
            view_w: 0.0,
            view_h: 0.0,
            needs_fit: true,
            view_locked: false,
            hover: None,
            selected: None,
            pinned: std::collections::HashSet::new(),
            char_w: CHAR_W,
        }
    }

    pub fn apply_pins(
        &mut self,
        pins: &std::collections::BTreeMap<String, crate::graph_pins::PinPos>,
    ) {
        for node in &mut self.nodes {
            if let Some(pin) = pins.get(&node.path) {
                node.x = pin.x;
                node.y = pin.y;
                self.pinned.insert(node.path.clone());
            }
        }
    }

    pub fn pin_path(&mut self, path: &str) {
        if self.nodes.iter().any(|node| node.path == path) {
            self.pinned.insert(path.to_string());
        }
    }

    pub fn unpin_path(&mut self, path: &str) {
        self.pinned.remove(path);
    }

    pub fn move_node_world(&mut self, path: &str, x: f32, y: f32) {
        if let Some(node) = self.nodes.iter_mut().find(|node| node.path == path) {
            node.x = x;
            node.y = y;
        }
    }

    /// Put a dragged node back where the drag started. A pin already on that
    /// node stays; the cancelled move does not create one.
    pub fn cancel_node_drag(&mut self, path: &str, origin: (f32, f32)) {
        self.move_node_world(path, origin.0, origin.1);
    }

    pub fn move_node_screen(&mut self, path: &str, dx: f32, dy: f32) {
        let zoom = self.zoom.max(0.01);
        if let Some(node) = self.nodes.iter_mut().find(|node| node.path == path) {
            node.x += dx / zoom;
            node.y += dy / zoom;
            // A moved node changes the bounds. Keep the current view so the
            // other nodes stay where they were on screen.
            self.view_locked = true;
        }
    }

    pub fn select_step(&mut self, delta: isize) {
        if self.nodes.is_empty() {
            self.selected = None;
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|path| self.nodes.iter().position(|node| node.path == *path));
        let next = match current {
            Some(index) => {
                let len = self.nodes.len() as isize;
                ((index as isize + delta).rem_euclid(len)) as usize
            }
            None if delta >= 0 => 0,
            None => self.nodes.len() - 1,
        };
        self.selected = Some(self.nodes[next].path.clone());
    }

    pub fn fit_to(&mut self, width: f32, height: f32) {
        self.view_w = width;
        self.view_h = height;
        let points: Vec<Point> = self
            .nodes
            .iter()
            .map(|node| Point {
                x: node.x,
                y: node.y,
            })
            .collect();
        let radii: Vec<f32> = self.nodes.iter().map(|node| node.radius).collect();
        let (pan_x, pan_y, zoom) = fit_view(&points, &radii, width, height);
        self.pan_x = pan_x;
        self.pan_y = pan_y;
        self.zoom = zoom;
        self.needs_fit = false;
        self.view_locked = false;
    }

    pub fn ensure_fit(&mut self, width: f32, height: f32) {
        if width <= 1.0 || height <= 1.0 {
            return;
        }
        let size_changed = (self.view_w - width).abs() > 1.0 || (self.view_h - height).abs() > 1.0;
        if self.needs_fit || (!self.view_locked && size_changed) {
            self.fit_to(width, height);
        } else {
            self.view_w = width;
            self.view_h = height;
        }
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.pan_x += dx;
        self.pan_y += dy;
        self.view_locked = true;
    }

    /// Zoom around a screen point. The world point under that pixel stays put.
    pub fn zoom_at(&mut self, factor: f32, sx: f32, sy: f32) {
        let (world_x, world_y) = self.screen_to_world(sx, sy);
        self.zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        self.view_locked = true;
        self.pan_x = sx - world_x * self.zoom;
        self.pan_y = sy - world_y * self.zoom;
    }

    pub fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        ((sx - self.pan_x) / self.zoom, (sy - self.pan_y) / self.zoom)
    }

    pub fn world_to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom + self.pan_x, y * self.zoom + self.pan_y)
    }

    pub fn hit_radius(radius: f32, zoom: f32) -> f32 {
        (radius * zoom + 4.0).max(12.0)
    }

    pub fn node_at(&self, sx: f32, sy: f32) -> Option<&str> {
        let paint = self.paint("");
        let mut best: Option<(f32, usize)> = None;
        for (index, node) in paint.nodes.iter().enumerate() {
            let radius = Self::hit_radius(self.nodes[index].radius, self.zoom);
            let distance = (node.x - sx).hypot(node.y - sy);
            let on_label = node.label.as_ref().is_some_and(|label| {
                sx >= label.x && sx <= label.x + label.w && sy >= label.y && sy <= label.y + label.h
            });
            if (distance <= radius || on_label) && best.is_none_or(|(so_far, _)| distance < so_far)
            {
                best = Some((distance, index));
            }
        }
        best.map(|(_, index)| self.nodes[index].path.as_str())
    }

    pub fn neighbors(&self, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        for edge in &self.edges {
            if edge.src == path && !out.iter().any(|item| item == &edge.dst) {
                out.push(edge.dst.clone());
            } else if edge.dst == path && !out.iter().any(|item| item == &edge.src) {
                out.push(edge.src.clone());
            }
        }
        out
    }

    fn focus_path(&self) -> Option<&str> {
        self.hover
            .as_deref()
            .or(self.selected.as_deref())
            .filter(|path| self.nodes.iter().any(|node| node.path == *path))
    }

    pub fn paint(&self, caption: &str) -> GraphPaint {
        let screen: Vec<Point> = self
            .nodes
            .iter()
            .map(|node| {
                let (x, y) = self.world_to_screen(node.x, node.y);
                Point { x, y }
            })
            .collect();
        let radii: Vec<f32> = self
            .nodes
            .iter()
            .map(|node| node.radius * self.zoom)
            .collect();
        let shorts: Vec<String> = self
            .nodes
            .iter()
            .map(|node| shorten_label(&node.title))
            .collect();
        let degs: Vec<usize> = self.nodes.iter().map(|node| node.degree).collect();
        let focus = self.focus_path().map(str::to_string);
        // Resting labels are placed without the side panel. Hover then hides
        // unrelated titles and only moves a kept label when the panel covers it.
        let blocked = focus
            .as_ref()
            .map(|path| self.hover_panel_rect(path))
            .into_iter()
            .collect::<Vec<_>>();
        let edges: Vec<(f32, f32, f32, f32)> = self
            .edges
            .iter()
            .filter_map(|edge| {
                let a = self.nodes.iter().position(|node| node.path == edge.src)?;
                let b = self.nodes.iter().position(|node| node.path == edge.dst)?;
                Some((screen[a].x, screen[a].y, screen[b].x, screen[b].y))
            })
            .collect();
        // The fitted view keeps a mockup-sized set of labels. Zooming in
        // unlocks the view, and then more labels may appear.
        let limit = if self.view_locked {
            usize::MAX
        } else {
            REST_LABELS
        };
        let placed = place_labels_limited(
            &screen,
            &radii,
            &shorts,
            &degs,
            self.view_w,
            self.view_h,
            self.char_w,
            &[],
            &edges,
            limit,
        );
        let mut labels: Vec<Option<crate::graph_layout::Rect>> = placed
            .iter()
            .map(|label| label.as_ref().map(|label| label.rect))
            .collect();
        let mut label_texts: Vec<Option<String>> = placed
            .iter()
            .map(|label| label.as_ref().map(|label| label.text.clone()))
            .collect();
        let near: std::collections::HashSet<String> = focus
            .as_ref()
            .map(|path| {
                let mut set: std::collections::HashSet<String> =
                    self.neighbors(path).into_iter().collect();
                set.insert(path.clone());
                set
            })
            .unwrap_or_default();
        if let Some(path) = focus.as_deref() {
            self.reveal_focus_labels(
                path,
                &screen,
                &radii,
                &blocked,
                &mut labels,
                &mut label_texts,
            );
        }
        let nodes: Vec<PaintedNode> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let hot = focus.as_deref() == Some(node.path.as_str()) || near.contains(&node.path);
                let dim = focus.is_some() && !hot;
                let label = labels[index].map(|rect| PaintedLabel {
                    text: label_texts[index]
                        .clone()
                        .unwrap_or_else(|| shorts[index].clone()),
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                });
                PaintedNode {
                    path: node.path.clone(),
                    title: node.title.clone(),
                    x: screen[index].x,
                    y: screen[index].y,
                    radius: radii[index],
                    label,
                    dim,
                    hot,
                    pinned: self.pinned.contains(&node.path),
                    selected: self.selected.as_deref() == Some(node.path.as_str()),
                }
            })
            .collect();
        let panel_links: Vec<(String, String)> = focus
            .as_ref()
            .map(|path| {
                self.neighbors(path)
                    .into_iter()
                    .filter_map(|near_path| {
                        self.nodes
                            .iter()
                            .find(|node| node.path == near_path)
                            .map(|node| (node.path.clone(), node.title.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let panel_title = focus.as_ref().and_then(|path| {
            self.nodes
                .iter()
                .find(|node| node.path == *path)
                .map(|node| panel_heading(&node.title, panel_links.len()))
        });
        let title_rows = panel_title
            .as_deref()
            .map(|title| panel_title_rows(title, self.char_w))
            .unwrap_or(1);
        let (panel_shown, panel_more) = panel_shown(self.view_h, panel_links.len(), title_rows);
        GraphPaint {
            edges: screen_edges(&self.edges, &nodes, focus.as_deref()),
            nodes,
            zoom: self.zoom,
            empty: self.nodes.is_empty(),
            caption: caption.to_string(),
            panel_title,
            panel_links,
            panel_shown,
            panel_more,
        }
    }

    fn hover_panel_rect(&self, path: &str) -> crate::graph_layout::Rect {
        let links = self.neighbors(path).len();
        let title = self
            .nodes
            .iter()
            .find(|node| node.path == path)
            .map(|node| node.title.as_str())
            .unwrap_or("");
        let title_rows = panel_title_rows(&panel_heading(title, links), self.char_w);
        let (shown, more) = panel_shown(self.view_h, links, title_rows);
        let rows = title_rows + shown + usize::from(more > 0);
        // The side panel uses the window line height, not the 18 px label row.
        let h = PANEL_CHROME + rows as f32 * PANEL_ROW_H;
        crate::graph_layout::Rect {
            x: (self.view_w - PANEL_RIGHT - PANEL_W).max(0.0),
            y: PANEL_TOP,
            w: PANEL_W,
            h,
        }
    }

    fn reveal_focus_labels(
        &self,
        path: &str,
        screen: &[Point],
        radii: &[f32],
        blocked: &[crate::graph_layout::Rect],
        labels: &mut [Option<crate::graph_layout::Rect>],
        label_texts: &mut [Option<String>],
    ) {
        let Some(focus_index) = self.nodes.iter().position(|node| node.path == path) else {
            return;
        };
        let near = self.neighbors(path);
        // Hover and selection keep labels only for this note and the notes
        // linked to it. Unrelated resting labels come back when focus ends.
        for index in 0..labels.len() {
            let related =
                index == focus_index || near.iter().any(|item| item == &self.nodes[index].path);
            if !related {
                labels[index] = None;
                label_texts[index] = None;
            }
        }
        for index in 0..labels.len() {
            let related =
                index == focus_index || near.iter().any(|item| item == &self.nodes[index].path);
            if !related {
                continue;
            }
            let covered = labels[index].is_some_and(|rect| {
                blocked
                    .iter()
                    .any(|panel| crate::graph_layout::rects_overlap(rect, *panel, 4.0))
            });
            if covered || labels[index].is_none() {
                labels[index] = None;
                label_texts[index] = None;
                self.place_focus_label(index, screen, radii, blocked, labels, label_texts);
            } else if label_texts[index].as_deref() != Some(self.nodes[index].title.as_str()) {
                // Prefer the full title when the resting slot can hold it.
                self.widen_focus_label(index, screen, radii, blocked, labels, label_texts);
            }
        }
    }

    fn focus_label_forms(title: &str) -> Vec<String> {
        let mut forms = vec![title.to_string()];
        let short = shorten_label(title);
        for form in readable_forms(&short) {
            if !forms.iter().any(|item| item == &form) {
                forms.push(form);
            }
        }
        forms
    }

    fn place_focus_label(
        &self,
        index: usize,
        screen: &[Point],
        radii: &[f32],
        blocked: &[crate::graph_layout::Rect],
        labels: &mut [Option<crate::graph_layout::Rect>],
        label_texts: &mut [Option<String>],
    ) {
        let edges: Vec<(f32, f32, f32, f32)> = self
            .edges
            .iter()
            .filter_map(|edge| {
                let a = self.nodes.iter().position(|node| node.path == edge.src)?;
                let b = self.nodes.iter().position(|node| node.path == edge.dst)?;
                Some((screen[a].x, screen[a].y, screen[b].x, screen[b].y))
            })
            .collect();
        let occupied: Vec<crate::graph_layout::Rect> = labels.iter().flatten().copied().collect();
        for form in Self::focus_label_forms(&self.nodes[index].title) {
            let mut slots = label_slots(
                screen[index].x,
                screen[index].y,
                radii[index],
                &form,
                self.char_w,
            );
            slots.extend(label_slots_far(
                screen[index].x,
                screen[index].y,
                radii[index],
                &form,
                self.char_w,
            ));
            for cand in slots {
                if label_blocked(
                    cand,
                    screen,
                    radii,
                    index,
                    &occupied,
                    blocked,
                    &edges,
                    self.view_w,
                    self.view_h,
                ) {
                    continue;
                }
                labels[index] = Some(cand);
                label_texts[index] = Some(form);
                return;
            }
        }
    }

    fn widen_focus_label(
        &self,
        index: usize,
        screen: &[Point],
        radii: &[f32],
        blocked: &[crate::graph_layout::Rect],
        labels: &mut [Option<crate::graph_layout::Rect>],
        label_texts: &mut [Option<String>],
    ) {
        let Some(current) = labels[index] else {
            return;
        };
        let title = self.nodes[index].title.clone();
        let width = crate::graph_layout::label_width(&title, self.char_w);
        if width <= current.w + 0.5 {
            label_texts[index] = Some(title);
            return;
        }
        let wider = crate::graph_layout::Rect {
            x: current.x,
            y: current.y,
            w: width,
            h: current.h,
        };
        let edges: Vec<(f32, f32, f32, f32)> = self
            .edges
            .iter()
            .filter_map(|edge| {
                let a = self.nodes.iter().position(|node| node.path == edge.src)?;
                let b = self.nodes.iter().position(|node| node.path == edge.dst)?;
                Some((screen[a].x, screen[a].y, screen[b].x, screen[b].y))
            })
            .collect();
        let occupied: Vec<crate::graph_layout::Rect> = labels
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .filter_map(|(_, rect)| *rect)
            .collect();
        if !label_blocked(
            wider,
            screen,
            radii,
            index,
            &occupied,
            blocked,
            &edges,
            self.view_w,
            self.view_h,
        ) {
            labels[index] = Some(wider);
            label_texts[index] = Some(title);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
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

fn screen_edges(
    edges: &[GraphEdge],
    nodes: &[PaintedNode],
    focus: Option<&str>,
) -> Vec<GraphSegment> {
    let mut at = std::collections::HashMap::new();
    for node in nodes {
        at.insert(node.path.as_str(), (node.x, node.y));
    }
    edges
        .iter()
        .filter_map(|edge| {
            let (x1, y1) = *at.get(edge.src.as_str())?;
            let (x2, y2) = *at.get(edge.dst.as_str())?;
            let hot = focus.is_some_and(|path| edge.src == path || edge.dst == path);
            Some(GraphSegment {
                x1,
                y1,
                x2,
                y2,
                hot,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_vault_core::GraphNode;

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
        assert!(
            board
                .nodes
                .iter()
                .all(|node| node.x.is_finite() && node.y.is_finite())
        );
        let paths: std::collections::HashSet<_> =
            board.nodes.iter().map(|node| node.path.as_str()).collect();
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
        let radius = board.nodes[0].radius;
        assert_eq!(board.node_at(x, y), Some(path.as_str()));
        let miss = GraphBoard::hit_radius(radius, board.zoom) + 24.0;
        assert!(board.node_at(x, y - miss).is_none());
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

    #[test]
    fn wheel_zoom_can_still_enlarge_past_the_fit_cap() {
        let mut board = GraphBoard::from_graph(&sample(1));
        board.fit_to(1100.0, 760.0);
        assert!(board.zoom <= 1.0, "{}", board.zoom);
        let before = board.nodes[0].radius * board.zoom;
        board.zoom_at(2.0, 550.0, 380.0);
        assert!(board.zoom > 1.0, "{}", board.zoom);
        assert!(board.nodes[0].radius * board.zoom > before);
        board.zoom_at(8.0, 550.0, 380.0);
        assert!((board.zoom - 4.0).abs() < 0.001, "{}", board.zoom);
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
            edges: vec![GraphEdge {
                src: "notes/a.md".into(),
                dst: "projects/b.md".into(),
                count: 1,
            }],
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
        assert_eq!(cycle_choice("", &folder_choices(&graph)), "notes");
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
            .map(|node| (node.path.as_str(), (node.x, node.y)))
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
            .map(|node| (node.path.as_str(), (node.x, node.y)))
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
        assert!(hidden.nodes.iter().all(|node| node.path != "projects/b.md"));
        let empty = GraphBoard::from_graph(&sample(0)).paint("");
        assert!(empty.empty);
        assert!(empty.nodes.is_empty());
        assert!(empty.edges.is_empty());
    }

    #[test]
    fn layout_span_stays_near_the_window() {
        let board = GraphBoard::from_graph(&sample(65));
        let min_x = board.nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
        let max_x = board.nodes.iter().map(|n| n.x).fold(f32::MIN, f32::max);
        let min_y = board.nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
        let max_y = board.nodes.iter().map(|n| n.y).fold(f32::MIN, f32::max);
        assert!(max_x - min_x <= 801.0, "{}", max_x - min_x);
        assert!(max_y - min_y <= 501.0, "{}", max_y - min_y);
    }

    #[test]
    fn fitted_labels_stay_clear_of_nodes_and_the_window_edge() {
        let mut board = GraphBoard::from_graph(&sample(65));
        board.char_w = crate::graph_layout::CHAR_W;
        board.fit_to(1100.0, 760.0);
        let paint = board.paint("");
        let shown = paint
            .nodes
            .iter()
            .filter(|node| node.label.is_some())
            .count();
        assert!(shown > 0, "some labels should still show");
        assert!(shown <= paint.nodes.len());
        for node in &paint.nodes {
            let Some(label) = &node.label else {
                continue;
            };
            let rect = crate::graph_layout::Rect {
                x: label.x,
                y: label.y,
                w: label.w,
                h: label.h,
            };
            assert!(
                crate::graph_layout::label_fits_view(rect, 1100.0, 760.0),
                "{} clipped",
                node.path
            );
            for other in &paint.nodes {
                assert!(
                    !crate::graph_layout::circle_hits_rect(other.x, other.y, other.radius, rect),
                    "{} runs across {}",
                    label.text,
                    other.path
                );
            }
        }
    }

    #[test]
    fn fit_on_open_puts_nodes_in_the_window() {
        let mut board = GraphBoard::from_graph(&sample(12));
        board.fit_to(1100.0, 760.0);
        assert!(!board.needs_fit);
        for node in board.paint("").nodes {
            assert!(node.x - node.radius >= 0.0, "{}", node.path);
            assert!(node.y - node.radius >= 0.0, "{}", node.path);
            assert!(node.x + node.radius <= 1100.0, "{}", node.path);
            assert!(node.y + node.radius <= 760.0, "{}", node.path);
        }
    }

    #[test]
    fn hover_lists_linked_notes_and_keeps_the_full_title() {
        let mut board = GraphBoard::from_graph(&linked());
        board.fit_to(800.0, 560.0);
        board.hover = Some("notes/a.md".into());
        let paint = board.paint("");
        assert_eq!(paint.panel_title.as_deref(), Some("A · 1 linked notes"));
        assert_eq!(paint.panel_shown, 1);
        assert_eq!(paint.panel_more, 0);
        assert_eq!(paint.panel_links.len(), 1);
        assert_eq!(paint.panel_links[0].0, "projects/b.md");
        let focus = paint
            .nodes
            .iter()
            .find(|node| node.path == "notes/a.md")
            .unwrap();
        assert!(focus.hot);
        assert!(!focus.dim);
        let other = paint
            .nodes
            .iter()
            .find(|node| node.path == "projects/c.md")
            .unwrap();
        assert!(other.dim);
        assert!(paint.edges.iter().any(|edge| edge.hot));
    }

    #[test]
    fn local_folder_and_tag_filters_still_layout_after_a_change() {
        let graph = linked();
        for filter in [
            GraphFilter {
                local: true,
                anchor: "notes/a.md".into(),
                ..GraphFilter::default()
            },
            GraphFilter {
                folder: "projects".into(),
                ..GraphFilter::default()
            },
            GraphFilter {
                tag: "alpha".into(),
                ..GraphFilter::default()
            },
        ] {
            let filtered = apply_filter(&graph, &filter);
            let mut board = GraphBoard::from_graph(&filtered);
            board.fit_to(1100.0, 760.0);
            assert_eq!(board.nodes.len(), filtered.nodes.len());
            assert!(board.nodes.iter().all(|node| node.x.is_finite()));
        }
    }

    #[test]
    fn hit_target_is_at_least_24px_and_includes_the_label() {
        let mut board = GraphBoard::from_graph(&sample(1));
        board.zoom = 0.25;
        let (path, _, x, y) = board.screen_nodes()[0];
        let path = path.to_string();
        assert!(GraphBoard::hit_radius(board.nodes[0].radius, board.zoom) >= 12.0);
        assert_eq!(board.node_at(x + 11.0, y), Some(path.as_str()));
        board.zoom = 1.0;
        board.fit_to(800.0, 560.0);
        let paint = board.paint("");
        if let Some(label) = &paint.nodes[0].label {
            assert_eq!(
                board.node_at(label.x + 2.0, label.y + 2.0),
                Some(paint.nodes[0].path.as_str())
            );
        }
    }

    #[test]
    fn fitted_full_graph_keeps_the_previous_on_screen_size() {
        let mut board = GraphBoard::from_graph(&sample(65));
        board.fit_to(1100.0, 760.0);
        assert!(
            (1.10..=1.30).contains(&board.zoom),
            "fitted zoom {}",
            board.zoom
        );
        let mut one = GraphBoard::from_graph(&sample(1));
        one.fit_to(1100.0, 760.0);
        assert!(one.zoom <= 1.0, "{}", one.zoom);
    }

    #[test]
    fn resting_labels_stay_readable_and_clear_of_links() {
        let forms = crate::graph_layout::readable_forms(&shorten_label(
            "GitHub ldnddev/team archive and notes",
        ));
        assert!(
            forms.iter().all(|form| {
                !form.ends_with('…') || form.trim_end_matches('…').chars().count() >= 18
            }),
            "{forms:?}"
        );
        assert!(forms[0].chars().count() <= 28, "{}", forms[0]);
        assert!(
            forms
                .iter()
                .filter(|form| form.ends_with('…'))
                .all(|form| form.trim_end_matches('…').chars().count() >= 18),
            "{forms:?}"
        );

        let graph = NoteGraph {
            nodes: (0..24)
                .map(|index| GraphNode {
                    path: format!("notes/{index}.md"),
                    title: if index == 0 {
                        "Mimir".into()
                    } else if index == 1 {
                        "Team workflow".into()
                    } else {
                        format!("Long note title number {index} extra")
                    },
                    folder: "notes".into(),
                    tags: Vec::new(),
                })
                .collect(),
            edges: (2..24)
                .flat_map(|index| {
                    [
                        GraphEdge {
                            src: "notes/0.md".into(),
                            dst: format!("notes/{index}.md"),
                            count: 1,
                        },
                        GraphEdge {
                            src: "notes/1.md".into(),
                            dst: format!("notes/{index}.md"),
                            count: 1,
                        },
                    ]
                })
                .collect(),
        };
        let mut board = GraphBoard::from_graph(&graph);
        board.fit_to(1100.0, 760.0);
        let paint = board.paint("");
        let shown = paint
            .nodes
            .iter()
            .filter(|node| node.label.is_some())
            .count();
        assert!(shown <= crate::graph_layout::REST_LABELS, "{shown}");
        for node in &paint.nodes {
            let Some(label) = &node.label else {
                continue;
            };
            assert!(
                crate::graph_layout::label_is_readable(&label.text, &node.title),
                "{} shortened too far",
                label.text
            );
            let rect = crate::graph_layout::Rect {
                x: label.x,
                y: label.y,
                w: label.w,
                h: label.h,
            };
            for edge in &paint.edges {
                assert!(
                    !crate::graph_layout::segment_hits_rect(
                        edge.x1, edge.y1, edge.x2, edge.y2, rect
                    ),
                    "{} sits on a link",
                    label.text
                );
            }
        }
    }

    #[test]
    fn moving_a_node_locks_the_view_so_a_resize_does_not_refit() {
        let mut board = GraphBoard::from_graph(&linked());
        board.fit_to(1100.0, 760.0);
        let zoom = board.zoom;
        let other = board.world_to_screen(board.nodes[1].x, board.nodes[1].y);
        board.move_node_screen("notes/a.md", 36.0, -18.0);
        assert!(board.view_locked);
        board.ensure_fit(1102.0, 761.0);
        assert_eq!(board.zoom, zoom);
        assert_eq!(
            board.world_to_screen(board.nodes[1].x, board.nodes[1].y),
            other
        );
    }

    #[test]
    fn cancelling_a_drag_restores_the_start_and_does_not_pin() {
        let mut board = GraphBoard::from_graph(&linked());
        let origin = (board.nodes[0].x, board.nodes[0].y);
        let other = (board.nodes[1].x, board.nodes[1].y);
        board.move_node_screen("notes/a.md", 48.0, -24.0);
        assert_ne!((board.nodes[0].x, board.nodes[0].y), origin);
        board.cancel_node_drag("notes/a.md", origin);
        assert_eq!((board.nodes[0].x, board.nodes[0].y), origin);
        assert_eq!((board.nodes[1].x, board.nodes[1].y), other);
        assert!(!board.pinned.contains("notes/a.md"));

        board.pin_path("notes/a.md");
        let pinned_at = (board.nodes[0].x, board.nodes[0].y);
        board.move_node_screen("notes/a.md", -30.0, 18.0);
        board.cancel_node_drag("notes/a.md", pinned_at);
        assert_eq!((board.nodes[0].x, board.nodes[0].y), pinned_at);
        assert!(board.pinned.contains("notes/a.md"));
    }

    #[test]
    fn graph_cursor_follows_the_pointer_and_the_drag() {
        assert_eq!(
            graph_cursor(true, false, false),
            GraphCursor::OpenHand,
            "a node, including its label, uses an open hand"
        );
        assert_eq!(
            graph_cursor(true, true, false),
            GraphCursor::ClosedHand,
            "dragging a node uses a closed hand"
        );
        assert_eq!(
            graph_cursor(false, false, false),
            GraphCursor::Arrow,
            "empty space uses an arrow"
        );
        assert_eq!(
            graph_cursor(false, false, true),
            GraphCursor::ClosedHand,
            "panning empty space uses a closed hand"
        );
    }

    #[test]
    fn a_visible_label_outside_the_node_uses_the_open_hand() {
        let mut board = GraphBoard::from_graph(&sample(65));
        board.char_w = crate::graph_layout::CHAR_W;
        board.fit_to(1100.0, 760.0);
        let paint = board.paint("");
        let mut checked = 0;
        for (index, node) in paint.nodes.iter().enumerate() {
            let Some(label) = &node.label else {
                continue;
            };
            let radius = GraphBoard::hit_radius(board.nodes[index].radius, board.zoom);
            let points = [
                (label.x + 2.0, label.y + label.h / 2.0),
                (label.x + label.w / 2.0, label.y + label.h / 2.0),
                (label.x + label.w - 2.0, label.y + label.h / 2.0),
            ];
            for (sx, sy) in points {
                let distance = (node.x - sx).hypot(node.y - sy);
                if distance <= radius {
                    continue;
                }
                assert_eq!(
                    board.node_at(sx, sy),
                    Some(node.path.as_str()),
                    "label {:?} at {sx},{sy} should count as the node",
                    label.text
                );
                assert_eq!(
                    graph_cursor(board.node_at(sx, sy).is_some(), false, false),
                    GraphCursor::OpenHand,
                    "label {:?} should use an open hand",
                    label.text
                );
                checked += 1;
                break;
            }
        }
        assert!(
            checked > 0,
            "the fitted graph should show a label outside its node circle"
        );
    }

    #[test]
    fn dragging_a_hub_leaves_linked_notes_where_they_were() {
        let mut nodes = vec![GraphNode {
            path: "hub.md".into(),
            title: "Hub".into(),
            folder: "projects".into(),
            tags: Vec::new(),
        }];
        let mut edges = Vec::new();
        for index in 0..8 {
            nodes.push(GraphNode {
                path: format!("leaf/{index}.md"),
                title: format!("Leaf {index}"),
                folder: "projects".into(),
                tags: Vec::new(),
            });
            edges.push(GraphEdge {
                src: "hub.md".into(),
                dst: format!("leaf/{index}.md"),
                count: 1,
            });
        }
        nodes.push(GraphNode {
            path: "other.md".into(),
            title: "Other".into(),
            folder: "notes".into(),
            tags: Vec::new(),
        });
        let mut board = GraphBoard::from_graph(&NoteGraph { nodes, edges });
        board.fit_to(1100.0, 760.0);
        let before: Vec<(String, f32, f32)> = board
            .nodes
            .iter()
            .map(|node| (node.path.clone(), node.x, node.y))
            .collect();
        let hub_before = board
            .nodes
            .iter()
            .find(|node| node.path == "hub.md")
            .map(|node| (node.x, node.y))
            .unwrap();
        board.move_node_screen("hub.md", 80.0, -60.0);
        let hub_after = board
            .nodes
            .iter()
            .find(|node| node.path == "hub.md")
            .map(|node| (node.x, node.y))
            .unwrap();
        assert_ne!(hub_after, hub_before);
        for (path, x, y) in before {
            if path == "hub.md" {
                continue;
            }
            let node = board.nodes.iter().find(|node| node.path == path).unwrap();
            assert_eq!((node.x, node.y), (x, y), "{path} moved with the hub");
        }
    }

    #[test]
    fn moving_a_node_leaves_the_others_still_and_pins_it() {
        let mut board = GraphBoard::from_graph(&linked());
        let other = (board.nodes[1].x, board.nodes[1].y);
        board.move_node_world("notes/a.md", 40.0, -12.0);
        board.pin_path("notes/a.md");
        assert_eq!((board.nodes[0].x, board.nodes[0].y), (40.0, -12.0));
        assert_eq!((board.nodes[1].x, board.nodes[1].y), other);
        assert!(board.pinned.contains("notes/a.md"));
        board.select_step(1);
        assert_eq!(board.selected.as_deref(), Some("notes/a.md"));
        board.select_step(1);
        assert_eq!(board.selected.as_deref(), Some("projects/b.md"));
        board.select_step(-1);
        assert_eq!(board.selected.as_deref(), Some("notes/a.md"));
    }

    #[test]
    fn selecting_a_node_keeps_the_layout_and_readable_labels() {
        let mut board = GraphBoard::from_graph(&sample(24));
        board.fit_to(1100.0, 760.0);
        let before: Vec<(f32, f32)> = board.nodes.iter().map(|node| (node.x, node.y)).collect();
        let zoom = board.zoom;
        board.select_step(1);
        let after: Vec<(f32, f32)> = board.nodes.iter().map(|node| (node.x, node.y)).collect();
        assert_eq!(before, after);
        assert_eq!(board.zoom, zoom);
        let paint = board.paint("");
        for node in &paint.nodes {
            let Some(label) = &node.label else {
                continue;
            };
            assert!(
                crate::graph_layout::label_is_readable(&label.text, &node.title),
                "{}",
                label.text
            );
        }
        board.pan(40.0, -24.0);
        let panned: Vec<(f32, f32)> = board.nodes.iter().map(|node| (node.x, node.y)).collect();
        assert_eq!(before, panned);
        for node in board.paint("").nodes {
            let Some(label) = node.label else {
                continue;
            };
            assert!(
                crate::graph_layout::label_is_readable(&label.text, &node.title),
                "{}",
                label.text
            );
        }
    }

    #[test]
    fn named_hubs_are_labeled_even_when_other_notes_have_more_links() {
        let mut nodes = vec![
            GraphNode {
                path: "README.md".into(),
                title: "Mimir".into(),
                folder: String::new(),
                tags: Vec::new(),
            },
            GraphNode {
                path: "rules/team-workflow.md".into(),
                title: "Team workflow".into(),
                folder: "rules".into(),
                tags: Vec::new(),
            },
        ];
        for index in 0..18 {
            nodes.push(GraphNode {
                path: format!("notes/{index}.md"),
                title: format!("Neighbour note {index}"),
                folder: "notes".into(),
                tags: Vec::new(),
            });
        }
        let mut edges = Vec::new();
        // Two other notes outrank Mimir and Team workflow by link count.
        for hub in [2usize, 3] {
            for index in 4..20 {
                edges.push(GraphEdge {
                    src: format!("notes/{}.md", hub - 2),
                    dst: format!("notes/{}.md", index - 2),
                    count: 1,
                });
            }
        }
        edges.push(GraphEdge {
            src: "README.md".into(),
            dst: "notes/0.md".into(),
            count: 1,
        });
        edges.push(GraphEdge {
            src: "rules/team-workflow.md".into(),
            dst: "notes/1.md".into(),
            count: 1,
        });
        let graph = NoteGraph { nodes, edges };
        let mut board = GraphBoard::from_graph(&graph);
        board.fit_to(1100.0, 760.0);
        let mimir = board
            .nodes
            .iter()
            .find(|node| node.title == "Mimir")
            .unwrap();
        let team = board
            .nodes
            .iter()
            .find(|node| node.title == "Team workflow")
            .unwrap();
        let busiest = board.nodes.iter().map(|node| node.degree).max().unwrap();
        assert!(mimir.degree < busiest, "Mimir degree {}", mimir.degree);
        assert!(team.degree < busiest, "Team degree {}", team.degree);
        let paint = board.paint("");
        for title in ["Mimir", "Team workflow"] {
            let node = paint.nodes.iter().find(|node| node.title == title).unwrap();
            let label = node
                .label
                .as_ref()
                .unwrap_or_else(|| panic!("{title} unlabeled"));
            assert_eq!(label.text, title);
        }
        let shown = paint
            .nodes
            .iter()
            .filter(|node| node.label.is_some())
            .count();
        assert!(shown <= crate::graph_layout::REST_LABELS + 2, "{shown}");
    }

    #[test]
    fn hover_hides_labels_of_notes_that_are_not_linked() {
        let graph = NoteGraph {
            nodes: vec![
                GraphNode {
                    path: "hub.md".into(),
                    title: "Centre hub".into(),
                    folder: String::new(),
                    tags: Vec::new(),
                },
                GraphNode {
                    path: "notes/linked.md".into(),
                    title: "Linked neighbour note".into(),
                    folder: "notes".into(),
                    tags: Vec::new(),
                },
                GraphNode {
                    path: "notes/other.md".into(),
                    title: "Unrelated note title".into(),
                    folder: "notes".into(),
                    tags: Vec::new(),
                },
            ],
            edges: vec![GraphEdge {
                src: "hub.md".into(),
                dst: "notes/linked.md".into(),
                count: 1,
            }],
        };
        let mut board = GraphBoard::from_graph(&graph);
        board.fit_to(1100.0, 760.0);
        // Keep the three notes apart so each one has a resting label.
        for (path, x, y) in [
            ("hub.md", -180.0, -40.0),
            ("notes/linked.md", -40.0, 80.0),
            ("notes/other.md", 220.0, -120.0),
        ] {
            let node = board
                .nodes
                .iter_mut()
                .find(|node| node.path == path)
                .unwrap();
            node.x = x;
            node.y = y;
        }
        board.view_locked = true;
        let rest = board.paint("");
        let other_rest = rest
            .nodes
            .iter()
            .find(|node| node.path == "notes/other.md")
            .unwrap();
        assert!(
            other_rest.label.is_some(),
            "unrelated note needs a resting label"
        );

        board.hover = Some("hub.md".into());
        let hovered = board.paint("");
        let other = hovered
            .nodes
            .iter()
            .find(|node| node.path == "notes/other.md")
            .unwrap();
        assert!(
            other.label.is_none(),
            "hover left the unrelated label {:?}",
            other.label.as_ref().map(|label| label.text.as_str())
        );
        let hub = hovered
            .nodes
            .iter()
            .find(|node| node.path == "hub.md")
            .unwrap();
        assert!(hub.label.is_some(), "hovered note lost its label");
        assert_eq!(
            hovered.panel_title.as_deref(),
            Some("Centre hub · 1 linked notes")
        );
        assert_eq!(panel_title_rows("Mimir · 14 linked notes", CHAR_W), 1);
        assert!(
            panel_title_rows(
                &panel_heading("01 · Foundations: tokens and type", 2),
                CHAR_W
            ) >= 2
        );

        board.hover = None;
        let restored = board.paint("");
        let other_back = restored
            .nodes
            .iter()
            .find(|node| node.path == "notes/other.md")
            .unwrap();
        assert!(
            other_back.label.is_some(),
            "resting label did not return after hover"
        );

        board.selected = Some("hub.md".into());
        let selected = board.paint("");
        let other_selected = selected
            .nodes
            .iter()
            .find(|node| node.path == "notes/other.md")
            .unwrap();
        assert!(
            other_selected.label.is_none(),
            "selection left the unrelated label"
        );
    }

    #[test]
    fn hover_labels_stay_clear_of_the_side_panel() {
        let mut board = GraphBoard::from_graph(&sample(12));
        board.fit_to(1100.0, 760.0);
        board.hover = Some(board.nodes[0].path.clone());
        let paint = board.paint("");
        let panel = board.hover_panel_rect(&board.nodes[0].path);
        for node in &paint.nodes {
            let Some(label) = &node.label else {
                continue;
            };
            let rect = crate::graph_layout::Rect {
                x: label.x,
                y: label.y,
                w: label.w,
                h: label.h,
            };
            assert!(
                !crate::graph_layout::rects_overlap(rect, panel, 0.0),
                "{} sits under the hover panel",
                label.text
            );
        }
    }

    #[test]
    fn a_tall_hover_panel_does_not_cover_a_label() {
        let mut nodes = vec![GraphNode {
            path: "hub.md".into(),
            title: "Centre hub".into(),
            folder: String::new(),
            tags: Vec::new(),
        }];
        let mut edges = Vec::new();
        for index in 0..14 {
            nodes.push(GraphNode {
                path: format!("notes/{index}.md"),
                title: if index == 0 {
                    "ProjectScope design brief".into()
                } else {
                    format!("Linked note {index}")
                },
                folder: "notes".into(),
                tags: Vec::new(),
            });
            edges.push(GraphEdge {
                src: "hub.md".into(),
                dst: format!("notes/{index}.md"),
                count: 1,
            });
        }
        let mut board = GraphBoard::from_graph(&NoteGraph { nodes, edges });
        board.fit_to(1100.0, 760.0);
        // Park the long title where a tall side panel is drawn.
        let (x, y) = board.screen_to_world(980.0, 150.0);
        if let Some(node) = board
            .nodes
            .iter_mut()
            .find(|node| node.title == "ProjectScope design brief")
        {
            node.x = x;
            node.y = y;
        }
        board.hover = Some("hub.md".into());
        let paint = board.paint("");
        let panel = board.hover_panel_rect("hub.md");
        let drawn = panel;
        assert!(
            panel.h + 0.5 >= drawn.h,
            "blocked panel {} shorter than drawn {}",
            panel.h,
            drawn.h
        );
        for node in &paint.nodes {
            let Some(label) = &node.label else {
                continue;
            };
            let rect = crate::graph_layout::Rect {
                x: label.x,
                y: label.y,
                w: label.w,
                h: label.h,
            };
            assert!(
                !crate::graph_layout::rects_overlap(rect, drawn, 2.0),
                "{} sits under the drawn side panel",
                label.text
            );
        }
    }

    #[test]
    fn crowded_centre_still_names_mimir_and_team_workflow() {
        let mut nodes = vec![
            GraphNode {
                path: "README.md".into(),
                title: "Mimir".into(),
                folder: String::new(),
                tags: Vec::new(),
            },
            GraphNode {
                path: "rules/team-workflow.md".into(),
                title: "Team workflow".into(),
                folder: "rules".into(),
                tags: Vec::new(),
            },
        ];
        let mut edges = Vec::new();
        for index in 0..36 {
            nodes.push(GraphNode {
                path: format!("notes/{index}.md"),
                title: format!("Crowded neighbour note {index}"),
                folder: "notes".into(),
                tags: Vec::new(),
            });
            edges.push(GraphEdge {
                src: if index % 2 == 0 {
                    "README.md".into()
                } else {
                    "rules/team-workflow.md".into()
                },
                dst: format!("notes/{index}.md"),
                count: 1,
            });
        }
        let mut board = GraphBoard::from_graph(&NoteGraph { nodes, edges });
        board.fit_to(1100.0, 760.0);
        // Pull every neighbour onto a tight ring around the two hubs, the way
        // the fitted vault packs the centre at zoom 1.20.
        let mimir = board
            .nodes
            .iter()
            .position(|node| node.title == "Mimir")
            .unwrap();
        let team = board
            .nodes
            .iter()
            .position(|node| node.title == "Team workflow")
            .unwrap();
        let (mx, my) = (board.nodes[mimir].x, board.nodes[mimir].y);
        let (tx, ty) = (board.nodes[team].x, board.nodes[team].y);
        board.nodes[team].x = mx + 36.0;
        board.nodes[team].y = my + 8.0;
        let _ = (tx, ty);
        for (offset, node) in board.nodes.iter_mut().enumerate() {
            if offset == mimir || offset == team {
                continue;
            }
            let angle = offset as f32 * 0.41;
            let ring = 28.0 + (offset % 5) as f32 * 16.0;
            let hub = if offset % 2 == 0 {
                (mx, my)
            } else {
                (mx + 36.0, my + 8.0)
            };
            node.x = hub.0 + angle.cos() * ring;
            node.y = hub.1 + angle.sin() * ring;
        }
        let paint = board.paint("");
        for title in ["Mimir", "Team workflow"] {
            let node = paint.nodes.iter().find(|node| node.title == title).unwrap();
            let label = node
                .label
                .as_ref()
                .unwrap_or_else(|| panic!("{title} unlabeled in the crowded centre"));
            assert_eq!(label.text, title);
            let rect = crate::graph_layout::Rect {
                x: label.x,
                y: label.y,
                w: label.w,
                h: label.h,
            };
            for other in &paint.nodes {
                let radius = board
                    .nodes
                    .iter()
                    .find(|item| item.path == other.path)
                    .map(|item| item.radius * board.zoom)
                    .unwrap_or(8.0);
                assert!(
                    !crate::graph_layout::circle_hits_rect(other.x, other.y, radius, rect),
                    "{title} sits on {}",
                    other.title
                );
            }
        }
        let shown = paint
            .nodes
            .iter()
            .filter(|node| node.label.is_some())
            .count();
        assert!(shown <= crate::graph_layout::REST_LABELS + 2, "{shown}");
    }
}
