//! Force-directed placement, label shortening, collision-free labels, and fit.

use dd_vault_core::{GraphEdge, GraphNode};

pub const MIN_DIAMETER: f32 = 18.0;
pub const MAX_DIAMETER: f32 = 26.0;
pub const LABEL_LIMIT: usize = 28;
/// A shortened label keeps at least this many characters before the ellipsis.
/// A full title may be shorter.
pub const LABEL_MIN: usize = 18;
/// Resting labels on the fitted graph. Hover, selection, and zoom can show more.
pub const REST_LABELS: usize = 38;
pub const LABEL_LINE_H: f32 = 17.0;
/// DejaVu Sans Mono at the window's 14 px text size. Measured advance is
/// 1233/2048*14 = 8.4287 px. 8.0 px boxes were too narrow, so labels ran
/// across nodes and past the window edge.
pub const CHAR_W: f32 = 8.43;
pub const LABEL_HALO: f32 = 3.0;
pub const VIEW_PAD_X: f32 = 8.0;
pub const VIEW_PAD_TOP: f32 = 36.0;
pub const VIEW_PAD_BOTTOM: f32 = 32.0;
pub const LAYOUT_K: f32 = 110.0;
pub const GROUP_PULL: f32 = 0.3;
pub const LAYOUT_ITERS: usize = 600;
pub const FIT_MARGIN: f32 = 56.0;
pub const ZOOM_MIN: f32 = 0.05;
pub const ZOOM_MAX: f32 = 4.0;
/// Automatic fit never enlarges nodes past their laid-out size.
/// Wheel zoom can still go up to `ZOOM_MAX`.
pub const FIT_ZOOM_MAX: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
}

pub fn node_diameter(degree: usize) -> f32 {
    (MIN_DIAMETER + (degree as f32).sqrt() * 1.6).clamp(MIN_DIAMETER, MAX_DIAMETER)
}

pub fn node_radius(degree: usize) -> f32 {
    node_diameter(degree) / 2.0
}

pub fn shorten_label(title: &str) -> String {
    shorten_to(title, LABEL_LIMIT)
}

pub fn shorten_to(title: &str, limit: usize) -> String {
    let chars: Vec<char> = title.chars().collect();
    if chars.len() <= limit {
        return title.to_string();
    }
    let keep = limit.saturating_sub(1).max(1);
    let mut cut: String = chars[..keep.min(chars.len())].iter().collect();
    while cut.ends_with(' ') {
        cut.pop();
    }
    cut.push('…');
    cut
}

pub fn folder_group(folder: &str) -> String {
    if folder.is_empty() {
        return "(root)".into();
    }
    let mut parts = folder.split('/');
    let first = parts.next().unwrap_or("");
    if first == "projects"
        && let Some(project) = parts.next()
    {
        return format!("projects/{project}");
    }
    first.to_string()
}

pub fn degrees(nodes: &[GraphNode], edges: &[GraphEdge]) -> Vec<usize> {
    let mut deg = vec![0usize; nodes.len()];
    let index: std::collections::HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.path.as_str(), i))
        .collect();
    for edge in edges {
        if let (Some(&a), Some(&b)) = (index.get(edge.src.as_str()), index.get(edge.dst.as_str()))
            && a != b
        {
            deg[a] += 1;
            deg[b] += 1;
        }
    }
    deg
}

/// Deterministic Fruchterman-Reingold layout with a light pull toward folder groups.
pub fn layout_force(nodes: &[GraphNode], edges: &[GraphEdge]) -> Vec<Point> {
    let n = nodes.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![Point { x: 0.0, y: 0.0 }];
    }
    let groups: Vec<String> = nodes
        .iter()
        .map(|node| folder_group(&node.folder))
        .collect();
    let mut unique = groups.clone();
    unique.sort();
    unique.dedup();
    unique.sort_by(|a, b| {
        a.starts_with("projects/")
            .cmp(&b.starts_with("projects/"))
            .then(a.cmp(b))
    });
    let group_index: Vec<usize> = groups
        .iter()
        .map(|group| unique.iter().position(|item| item == group).unwrap_or(0))
        .collect();
    let mut rng = Rng::new(1);
    let mut pos = init_groups(n, &group_index, unique.len(), &mut rng);
    let index: std::collections::HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.path.as_str(), i))
        .collect();
    let pairs: Vec<(usize, usize)> = edges
        .iter()
        .filter_map(|edge| {
            let a = *index.get(edge.src.as_str())?;
            let b = *index.get(edge.dst.as_str())?;
            (a != b).then_some((a, b))
        })
        .collect();
    let k = LAYOUT_K;
    let mut temp = k * 1.2;
    for _ in 0..LAYOUT_ITERS {
        let mut disp = vec![Point { x: 0.0, y: 0.0 }; n];
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                let dx = pos[i].x - pos[j].x;
                let dy = pos[i].y - pos[j].y;
                let dist = (dx * dx + dy * dy).sqrt() + 1e-6;
                let force = (k * k) / dist;
                disp[i].x += dx / dist * force;
                disp[i].y += dy / dist * force;
            }
        }
        for &(a, b) in &pairs {
            let dx = pos[a].x - pos[b].x;
            let dy = pos[a].y - pos[b].y;
            let dist = (dx * dx + dy * dy).sqrt() + 1e-6;
            let force = dist * dist / k;
            disp[a].x -= dx / dist * force;
            disp[a].y -= dy / dist * force;
            disp[b].x += dx / dist * force;
            disp[b].y += dy / dist * force;
        }
        for g in 0..unique.len() {
            let members: Vec<usize> = (0..n).filter(|&i| group_index[i] == g).collect();
            if members.is_empty() {
                continue;
            }
            let cx = members.iter().map(|&i| pos[i].x).sum::<f32>() / members.len() as f32;
            let cy = members.iter().map(|&i| pos[i].y).sum::<f32>() / members.len() as f32;
            for i in members {
                disp[i].x += (cx - pos[i].x) * GROUP_PULL;
                disp[i].y += (cy - pos[i].y) * GROUP_PULL;
            }
        }
        for i in 0..n {
            disp[i].x -= pos[i].x * 0.08;
            disp[i].y -= pos[i].y * 0.08;
            let len = (disp[i].x * disp[i].x + disp[i].y * disp[i].y).sqrt() + 1e-9;
            let step = len.min(temp);
            pos[i].x += disp[i].x / len * step;
            pos[i].y += disp[i].y / len * step;
        }
        temp = (temp * 0.985).max(k * 0.01);
    }
    // A 1100x760 window is wider than it is tall. Matching that shape lets
    // the fit use the width, so zoom stays near 1.18 and nodes keep their size.
    normalize_window(&mut pos, 800.0, 500.0);
    separate_nodes(&mut pos, 46.0);
    normalize_window(&mut pos, 800.0, 500.0);
    pos
}

/// Push nodes apart until neighbors have room for a short label.
fn separate_nodes(pos: &mut [Point], min_dist: f32) {
    for _ in 0..80 {
        let mut moved = false;
        for i in 0..pos.len() {
            for j in i + 1..pos.len() {
                let dx = pos[j].x - pos[i].x;
                let dy = pos[j].y - pos[i].y;
                let dist = (dx * dx + dy * dy).sqrt() + 1e-3;
                if dist >= min_dist {
                    continue;
                }
                let push = (min_dist - dist) * 0.5;
                let ux = dx / dist;
                let uy = dy / dist;
                pos[i].x -= ux * push;
                pos[i].y -= uy * push;
                pos[j].x += ux * push;
                pos[j].y += uy * push;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// Scale the graph to the window shape so fit zoom stays near the previous
/// full-graph size and nodes stay near their 18–26 px size.
fn normalize_window(pos: &mut [Point], target_w: f32, target_h: f32) {
    if pos.len() < 2 {
        return;
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for point in pos.iter() {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let scale_x = target_w / span_x;
    let scale_y = target_h / span_y;
    let cx = (min_x + max_x) / 2.0;
    let cy = (min_y + max_y) / 2.0;
    for point in pos.iter_mut() {
        point.x = (point.x - cx) * scale_x;
        point.y = (point.y - cy) * scale_y;
    }
}

fn init_groups(n: usize, group_index: &[usize], group_count: usize, rng: &mut Rng) -> Vec<Point> {
    let mut pos = vec![Point { x: 0.0, y: 0.0 }; n];
    let group_count = group_count.max(1);
    for g in 0..group_count {
        let angle = 2.0 * std::f32::consts::PI * g as f32 / group_count as f32;
        let cx = angle.cos() * 600.0;
        let cy = angle.sin() * 600.0;
        let members: Vec<usize> = (0..n).filter(|&i| group_index[i] == g).collect();
        let count = members.len().max(1);
        let ring = 40.0 + 12.0 * count as f32;
        for (j, i) in members.into_iter().enumerate() {
            let a = 2.0 * std::f32::consts::PI * j as f32 / count as f32;
            pos[i] = Point {
                x: cx + a.cos() * ring + rng.signed(3.0),
                y: cy + a.sin() * ring + rng.signed(3.0),
            };
        }
    }
    pos
}

/// Scale and centre so every node sits inside the window with a margin.
pub fn fit_view(points: &[Point], radii: &[f32], width: f32, height: f32) -> (f32, f32, f32) {
    if points.is_empty() || width <= 1.0 || height <= 1.0 {
        return (width / 2.0, height / 2.0, 1.0);
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (point, radius) in points.iter().zip(radii.iter()) {
        min_x = min_x.min(point.x - radius);
        min_y = min_y.min(point.y - radius);
        max_x = max_x.max(point.x + radius);
        max_y = max_y.max(point.y + radius);
    }
    let box_w = (max_x - min_x).max(1.0);
    let box_h = (max_y - min_y).max(1.0);
    let margin = FIT_MARGIN.min(width / 6.0).min(height / 6.0);
    let avail_w = (width - margin * 2.0).max(1.0);
    let avail_h = (height - margin * 2.0 - 24.0).max(1.0);
    let natural = (avail_w / box_w).min(avail_h / box_h);
    // A laid-out graph spans the window, and fit may rise above 1 so nodes
    // keep the previous on-screen size. A tiny cluster, including one note,
    // stays at normal node size. Wheel zoom still goes to ZOOM_MAX.
    let zoom = if box_w < 240.0 && box_h < 240.0 {
        natural.clamp(ZOOM_MIN, FIT_ZOOM_MAX)
    } else {
        natural.clamp(ZOOM_MIN, ZOOM_MAX)
    };
    let cx = (min_x + max_x) / 2.0;
    let cy = (min_y + max_y) / 2.0;
    let pan_x = width / 2.0 - cx * zoom;
    let pan_y = height / 2.0 - cy * zoom + 8.0;
    (pan_x, pan_y, zoom)
}

pub fn rects_overlap(a: Rect, b: Rect, pad: f32) -> bool {
    a.x - pad < b.right()
        && b.x - pad < a.right()
        && a.y - pad < b.bottom()
        && b.y - pad < a.bottom()
}

pub fn circle_hits_rect(cx: f32, cy: f32, r: f32, rect: Rect) -> bool {
    let nx = cx.clamp(rect.x, rect.right());
    let ny = cy.clamp(rect.y, rect.bottom());
    let dx = nx - cx;
    let dy = ny - cy;
    dx * dx + dy * dy < r * r
}

pub fn label_width(text: &str, char_w: f32) -> f32 {
    text.chars().count() as f32 * char_w.max(CHAR_W) + 2.0
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedLabel {
    pub rect: Rect,
    pub text: String,
}

fn halo_rect(rect: Rect) -> Rect {
    Rect {
        x: rect.x - LABEL_HALO,
        y: rect.y - 1.0,
        w: rect.w + LABEL_HALO * 2.0,
        h: rect.h + 2.0,
    }
}

pub fn label_fits_view(rect: Rect, width: f32, height: f32) -> bool {
    let rect = halo_rect(rect);
    rect.x >= VIEW_PAD_X
        && rect.y >= VIEW_PAD_TOP
        && rect.right() <= width - VIEW_PAD_X
        && rect.bottom() <= height - VIEW_PAD_BOTTOM
}

/// Eight candidate boxes around a node: right, left, below, above, then diagonals.
#[cfg_attr(not(test), allow(dead_code))]
pub fn label_candidates(x: f32, y: f32, radius: f32, text: &str) -> [Rect; 8] {
    label_candidates_with_width(x, y, radius, text, CHAR_W)
}

pub fn label_candidates_with_width(
    x: f32,
    y: f32,
    radius: f32,
    text: &str,
    char_w: f32,
) -> [Rect; 8] {
    let w = label_width(text, char_w);
    let h = LABEL_LINE_H;
    let g = 8.0;
    [
        Rect {
            x: x + radius + g,
            y: y - h / 2.0,
            w,
            h,
        },
        Rect {
            x: x - radius - g - w,
            y: y - h / 2.0,
            w,
            h,
        },
        Rect {
            x: x - w / 2.0,
            y: y + radius + g - 1.0,
            w,
            h,
        },
        Rect {
            x: x - w / 2.0,
            y: y - radius - g + 1.0 - h,
            w,
            h,
        },
        Rect {
            x: x + radius + g - 2.0,
            y: y - radius - g - h + 3.0,
            w,
            h,
        },
        Rect {
            x: x + radius + g - 2.0,
            y: y + radius + g - 3.0,
            w,
            h,
        },
        Rect {
            x: x - radius - g + 2.0 - w,
            y: y - radius - g - h + 3.0,
            w,
            h,
        },
        Rect {
            x: x - radius - g + 2.0 - w,
            y: y + radius + g - 3.0,
            w,
            h,
        },
    ]
}

/// Place labels for the most-linked notes first. Hide a label when no slot is free.
#[cfg_attr(not(test), allow(dead_code))]
pub fn place_labels(
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    degrees: &[usize],
    width: f32,
    height: f32,
) -> Vec<Option<Rect>> {
    place_labels_measured(screen, radii, texts, degrees, width, height, CHAR_W)
}

pub fn place_labels_measured(
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    degrees: &[usize],
    width: f32,
    height: f32,
    char_w: f32,
) -> Vec<Option<Rect>> {
    place_labels_blocked(screen, radii, texts, degrees, width, height, char_w, &[])
        .into_iter()
        .map(|label| label.map(|label| label.rect))
        .collect()
}

pub fn place_labels_blocked(
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    degrees: &[usize],
    width: f32,
    height: f32,
    char_w: f32,
    blocked: &[Rect],
) -> Vec<Option<PlacedLabel>> {
    place_labels_limited(
        screen,
        radii,
        texts,
        degrees,
        width,
        height,
        char_w,
        blocked,
        &[],
        usize::MAX,
    )
}

/// Place readable labels. `limit` caps how many resting labels are drawn.
/// Mimir and Team workflow are named even when that cap is reached.
#[allow(clippy::too_many_arguments)]
pub fn place_labels_limited(
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    degrees: &[usize],
    width: f32,
    height: f32,
    char_w: f32,
    blocked: &[Rect],
    edges: &[(f32, f32, f32, f32)],
    limit: usize,
) -> Vec<Option<PlacedLabel>> {
    let n = screen.len();
    let hubs = named_hubs(texts);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        hubs.contains(&b)
            .cmp(&hubs.contains(&a))
            .then(degrees[b].cmp(&degrees[a]))
            .then(a.cmp(&b))
    });
    let mut placed: Vec<Rect> = Vec::new();
    let mut out = vec![None; n];
    let mut shown = 0usize;
    // Reserve the two named hubs before any other label is placed.
    for &i in &hubs {
        if texts[i].is_empty() {
            continue;
        }
        if let Some(label) = place_hub_label(
            i, screen, radii, texts, width, height, char_w, blocked, edges, &placed,
        ) {
            placed.push(label.rect);
            out[i] = Some(label);
            shown += 1;
        }
    }
    for &i in &order {
        if texts[i].is_empty() || out[i].is_some() {
            continue;
        }
        let required = hubs.contains(&i);
        if shown >= limit && !required {
            continue;
        }
        let forms = readable_forms(&texts[i]);
        let mut chosen = None;
        // Hubs try the eight positions beside the node before any farther slot.
        'forms: for form in &forms {
            let slots = if required {
                label_candidates_with_width(screen[i].x, screen[i].y, radii[i], form, char_w)
                    .to_vec()
            } else {
                label_slots(screen[i].x, screen[i].y, radii[i], form, char_w)
            };
            for cand in slots {
                if label_blocked(
                    cand, screen, radii, i, &placed, blocked, edges, width, height,
                ) {
                    continue;
                }
                chosen = Some(PlacedLabel {
                    rect: cand,
                    text: form.clone(),
                });
                break 'forms;
            }
        }
        // Nearby slots can be full. A farther slot is fine when the label
        // stays readable and clear of nodes, other labels, and links.
        if chosen.is_none() {
            'far: for form in &forms {
                for cand in label_slots_far(screen[i].x, screen[i].y, radii[i], form, char_w) {
                    if label_blocked(
                        cand, screen, radii, i, &placed, blocked, edges, width, height,
                    ) {
                        continue;
                    }
                    chosen = Some(PlacedLabel {
                        rect: cand,
                        text: form.clone(),
                    });
                    break 'far;
                }
            }
        }
        if let Some(label) = chosen {
            placed.push(label.rect);
            out[i] = Some(label);
            shown += 1;
        }
    }
    // Hubs are named even when the centre is full. Hide a lower-priority
    // neighbour label to make a readable slot beside the hub.
    for &i in &hubs {
        if out[i].is_some() {
            continue;
        }
        if let Some(label) = place_hub_by_hiding_neighbor(
            i, screen, radii, texts, degrees, width, height, char_w, blocked, edges, &hubs,
            &mut out,
        ) {
            out[i] = Some(label);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn place_hub_label(
    index: usize,
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    width: f32,
    height: f32,
    char_w: f32,
    blocked: &[Rect],
    edges: &[(f32, f32, f32, f32)],
    placed: &[Rect],
) -> Option<PlacedLabel> {
    let forms = readable_forms(&texts[index]);
    for form in &forms {
        let mut slots = label_candidates_with_width(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        )
        .to_vec();
        slots.extend(label_slots(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        ));
        slots.extend(hub_slots_clear_of_links(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        ));
        for cand in slots {
            if label_blocked(
                cand, screen, radii, index, placed, blocked, edges, width, height,
            ) {
                continue;
            }
            return Some(PlacedLabel {
                rect: cand,
                text: form.clone(),
            });
        }
    }
    None
}

/// Slots between the link rays, and farther out when the centre is packed.
fn hub_slots_clear_of_links(x: f32, y: f32, radius: f32, text: &str, char_w: f32) -> Vec<Rect> {
    let mut slots = label_slots_far(x, y, radius, text, char_w);
    let w = label_width(text, char_w);
    let h = LABEL_LINE_H;
    for reach in [radius + 48.0, radius + 88.0, radius + 128.0, radius + 168.0] {
        for step in 0..24 {
            let angle = std::f32::consts::TAU * (step as f32 + 0.5) / 24.0;
            let dx = angle.cos();
            let dy = angle.sin();
            let extent = dx.abs() * w / 2.0 + dy.abs() * h / 2.0;
            let cx = x + dx * (reach + extent);
            let cy = y + dy * (reach + extent);
            slots.push(Rect {
                x: cx - w / 2.0,
                y: cy - h / 2.0,
                w,
                h,
            });
        }
    }
    slots
}

fn named_hubs(texts: &[String]) -> Vec<usize> {
    texts
        .iter()
        .enumerate()
        .filter(|(_, text)| text.as_str() == "Mimir" || text.as_str() == "Team workflow")
        .map(|(index, _)| index)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn place_hub_by_hiding_neighbor(
    index: usize,
    screen: &[Point],
    radii: &[f32],
    texts: &[String],
    _degrees: &[usize],
    width: f32,
    height: f32,
    char_w: f32,
    blocked: &[Rect],
    edges: &[(f32, f32, f32, f32)],
    hubs: &[usize],
    out: &mut [Option<PlacedLabel>],
) -> Option<PlacedLabel> {
    let forms = readable_forms(&texts[index]);
    for form in &forms {
        let mut slots = label_candidates_with_width(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        )
        .to_vec();
        slots.extend(label_slots(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        ));
        slots.extend(label_slots_far(
            screen[index].x,
            screen[index].y,
            radii[index],
            form,
            char_w,
        ));
        for cand in slots {
            let others: Vec<Rect> = out
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != index)
                .filter_map(|(_, label)| label.as_ref().map(|label| label.rect))
                .collect();
            if !label_blocked(
                cand, screen, radii, index, &others, blocked, edges, width, height,
            ) {
                return Some(PlacedLabel {
                    rect: cand,
                    text: form.clone(),
                });
            }
            // Hide every lower-priority label that covers this slot.
            let blockers: Vec<usize> = out
                .iter()
                .enumerate()
                .filter(|(j, label)| {
                    *j != index
                        && !hubs.contains(j)
                        && label.as_ref().is_some_and(|label| {
                            rects_overlap(halo_rect(cand), halo_rect(label.rect), 2.0)
                        })
                })
                .map(|(j, _)| j)
                .collect();
            if blockers.is_empty() {
                continue;
            }
            let kept: Vec<Rect> = out
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != index && !blockers.contains(j))
                .filter_map(|(_, label)| label.as_ref().map(|label| label.rect))
                .collect();
            if label_blocked(
                cand, screen, radii, index, &kept, blocked, edges, width, height,
            ) {
                continue;
            }
            for hide in blockers {
                out[hide] = None;
            }
            return Some(PlacedLabel {
                rect: cand,
                text: form.clone(),
            });
        }
    }
    None
}

/// Full label first, then a shorter form that stays readable.
/// Cuts shorter than 18 characters are treated as stubs and are not drawn.
pub fn readable_forms(text: &str) -> Vec<String> {
    let mut forms = Vec::new();
    let full = if text.chars().count() <= LABEL_LIMIT {
        text.to_string()
    } else {
        shorten_keep(text, LABEL_LIMIT - 1)
    };
    forms.push(full);
    let len = text.chars().count();
    if len > LABEL_MIN {
        let shorter = shorten_keep(text, LABEL_MIN);
        if kept_chars(&shorter) >= LABEL_MIN && !forms.iter().any(|form| form == &shorter) {
            forms.push(shorter);
        }
    }
    forms
}

fn shorten_keep(title: &str, keep: usize) -> String {
    let chars: Vec<char> = title.chars().collect();
    if chars.len() <= keep {
        return title.to_string();
    }
    let mut cut: String = chars[..keep.min(chars.len())].iter().collect();
    while cut.ends_with(' ') {
        cut.pop();
    }
    cut.push('…');
    cut
}

fn kept_chars(label: &str) -> usize {
    label.trim_end_matches('…').chars().count()
}

/// True when a drawn label is the full title or keeps 12 characters before the ellipsis.
#[cfg_attr(not(test), allow(dead_code))]
pub fn label_is_readable(label: &str, title: &str) -> bool {
    label == title || kept_chars(label) >= LABEL_MIN
}

pub fn label_slots(x: f32, y: f32, radius: f32, text: &str, char_w: f32) -> Vec<Rect> {
    let mut slots = label_candidates_with_width(x, y, radius, text, char_w).to_vec();
    let w = label_width(text, char_w);
    let h = LABEL_LINE_H;
    let far = radius + 28.0;
    slots.extend([
        Rect {
            x: x + far,
            y: y - h / 2.0,
            w,
            h,
        },
        Rect {
            x: x - far - w,
            y: y - h / 2.0,
            w,
            h,
        },
        Rect {
            x: x - w / 2.0,
            y: y + far,
            w,
            h,
        },
        Rect {
            x: x - w / 2.0,
            y: y - far - h,
            w,
            h,
        },
    ]);
    slots
}

/// Directions past a ring of neighbours, used only when a hub has no nearby slot.
pub fn label_slots_far(x: f32, y: f32, radius: f32, text: &str, char_w: f32) -> Vec<Rect> {
    let mut slots = label_slots(x, y, radius, text, char_w);
    let w = label_width(text, char_w);
    let h = LABEL_LINE_H;
    for reach in [
        radius + 16.0,
        radius + 36.0,
        radius + 52.0,
        radius + 76.0,
        radius + 104.0,
        radius + 136.0,
    ] {
        for step in 0..16 {
            let angle = std::f32::consts::TAU * step as f32 / 16.0;
            let dx = angle.cos();
            let dy = angle.sin();
            let extent = dx.abs() * w / 2.0 + dy.abs() * h / 2.0;
            let cx = x + dx * (reach + extent);
            let cy = y + dy * (reach + extent);
            slots.push(Rect {
                x: cx - w / 2.0,
                y: cy - h / 2.0,
                w,
                h,
            });
        }
    }
    slots
}

#[allow(clippy::too_many_arguments)]
pub fn label_blocked(
    cand: Rect,
    screen: &[Point],
    radii: &[f32],
    index: usize,
    placed: &[Rect],
    blocked: &[Rect],
    edges: &[(f32, f32, f32, f32)],
    width: f32,
    height: f32,
) -> bool {
    if width > 1.0 && height > 1.0 && !label_fits_view(cand, width, height) {
        return true;
    }
    let halo = halo_rect(cand);
    if placed
        .iter()
        .any(|other| rects_overlap(halo, halo_rect(*other), 2.0))
    {
        return true;
    }
    if blocked.iter().any(|other| rects_overlap(halo, *other, 4.0)) {
        return true;
    }
    if edges.iter().any(|&(x1, y1, x2, y2)| {
        segment_hits_rect(
            x1,
            y1,
            x2,
            y2,
            Rect {
                x: halo.x - 3.0,
                y: halo.y - 3.0,
                w: halo.w + 6.0,
                h: halo.h + 6.0,
            },
        )
    }) {
        return true;
    }
    screen.iter().enumerate().any(|(j, point)| {
        let extra = if j == index { 1.5 } else { 2.0 };
        circle_hits_rect(point.x, point.y, radii[j] + extra, halo)
    })
}

/// True when a link segment crosses the label box.
pub fn segment_hits_rect(x1: f32, y1: f32, x2: f32, y2: f32, rect: Rect) -> bool {
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let dx = x2 - x1;
    let dy = y2 - y1;
    let checks = [
        (-dx, x1 - rect.x),
        (dx, rect.x + rect.w - x1),
        (-dy, y1 - rect.y),
        (dy, rect.y + rect.h - y1),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-6 {
            if q < 0.0 {
                return false;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            if t > t1 {
                return false;
            }
            if t > t0 {
                t0 = t;
            }
        } else {
            if t < t0 {
                return false;
            }
            if t < t1 {
                t1 = t;
            }
        }
    }
    t0 <= t1
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as u32
    }
    fn signed(&mut self, amp: f32) -> f32 {
        let unit = (self.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0;
        unit * amp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dd_vault_core::{GraphEdge, GraphNode};

    fn node(path: &str, title: &str, folder: &str) -> GraphNode {
        GraphNode {
            path: path.into(),
            title: title.into(),
            folder: folder.into(),
            tags: Vec::new(),
        }
    }

    fn edge(src: &str, dst: &str) -> GraphEdge {
        GraphEdge {
            src: src.into(),
            dst: dst.into(),
            count: 1,
        }
    }

    #[test]
    fn shorten_keeps_short_titles_and_ellipsizes_long_ones() {
        assert_eq!(shorten_label("Team workflow"), "Team workflow");
        let long = "GitHub ldnddev/team archive and migration index";
        let short = shorten_label(long);
        assert!(short.chars().count() <= LABEL_LIMIT, "{short}");
        assert!(short.ends_with('…'), "{short}");
        assert_eq!(
            shorten_label("1234567890123456789012345678")
                .chars()
                .count(),
            28
        );
    }

    #[test]
    fn node_diameter_stays_between_18_and_26() {
        assert_eq!(node_diameter(0), 18.0);
        assert!(node_diameter(1) >= 18.0);
        assert_eq!(node_diameter(80), 26.0);
        assert!(node_diameter(4) > node_diameter(1));
    }

    #[test]
    fn folder_group_keeps_each_project_apart() {
        assert_eq!(folder_group(""), "(root)");
        assert_eq!(folder_group("rules"), "rules");
        assert_eq!(folder_group("projects/dd-airraid"), "projects/dd-airraid");
        assert_eq!(
            folder_group("projects/dd-siteforge-gui/docs"),
            "projects/dd-siteforge-gui"
        );
    }

    #[test]
    fn linked_notes_end_closer_than_an_unlinked_pair() {
        let nodes = vec![
            node("a.md", "A", "notes"),
            node("b.md", "B", "notes"),
            node("c.md", "C", "other"),
        ];
        let edges = vec![edge("a.md", "b.md")];
        let pos = layout_force(&nodes, &edges);
        let linked = (pos[0].x - pos[1].x).hypot(pos[0].y - pos[1].y);
        let apart = (pos[0].x - pos[2].x).hypot(pos[0].y - pos[2].y);
        assert!(linked < apart, "linked {linked} apart {apart}");
        assert!(pos.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }

    #[test]
    fn layout_is_deterministic_for_the_same_graph() {
        let nodes = vec![
            node("a.md", "A", "notes"),
            node("b.md", "B", "projects/x"),
            node("c.md", "C", "projects/y"),
        ];
        let edges = vec![edge("a.md", "b.md"), edge("b.md", "c.md")];
        assert_eq!(layout_force(&nodes, &edges), layout_force(&nodes, &edges));
    }

    #[test]
    fn fit_keeps_a_small_result_at_normal_node_size() {
        let one = [Point { x: 40.0, y: -10.0 }];
        let (pan_x, pan_y, zoom) = fit_view(&one, &[11.0], 1100.0, 760.0);
        assert!(zoom <= 1.0, "{zoom}");
        let screen_x = one[0].x * zoom + pan_x;
        let screen_y = one[0].y * zoom + pan_y;
        assert!((screen_x - 550.0).abs() < 1.0, "{screen_x}");
        assert!((screen_y - 388.0).abs() < 2.0, "{screen_y}");
        let few = [
            Point { x: -20.0, y: 0.0 },
            Point { x: 20.0, y: 8.0 },
            Point { x: 0.0, y: -16.0 },
        ];
        let (_, _, few_zoom) = fit_view(&few, &[10.0, 10.0, 10.0], 1100.0, 760.0);
        assert!(few_zoom <= 1.0, "{few_zoom}");
    }

    #[test]
    fn fit_puts_every_node_inside_the_window() {
        let points = vec![
            Point {
                x: -400.0,
                y: -200.0,
            },
            Point { x: 500.0, y: 300.0 },
            Point { x: 0.0, y: 0.0 },
        ];
        let radii = vec![13.0, 9.0, 11.0];
        let (pan_x, pan_y, zoom) = fit_view(&points, &radii, 1100.0, 760.0);
        for (point, radius) in points.iter().zip(radii.iter()) {
            let x = point.x * zoom + pan_x;
            let y = point.y * zoom + pan_y;
            assert!(x - radius * zoom >= 0.0, "{x}");
            assert!(y - radius * zoom >= 0.0, "{y}");
            assert!(x + radius * zoom <= 1100.0, "{x}");
            assert!(y + radius * zoom <= 760.0, "{y}");
        }
        let cx = points.iter().map(|p| p.x).sum::<f32>() / 3.0;
        let screen_cx = cx * zoom + pan_x;
        assert!((screen_cx - 550.0).abs() < 80.0, "{screen_cx}");
    }

    #[test]
    fn labels_do_not_overlap_each_other_or_foreign_nodes() {
        let screen = vec![
            Point { x: 80.0, y: 80.0 },
            Point { x: 220.0, y: 80.0 },
            Point { x: 80.0, y: 220.0 },
            Point { x: 220.0, y: 220.0 },
        ];
        let radii = vec![10.0; 4];
        let texts = vec![
            "Alpha note".into(),
            "Beta note".into(),
            "Gamma note".into(),
            "Delta note".into(),
        ];
        let degrees = vec![3, 2, 1, 0];
        let placed = place_labels(&screen, &radii, &texts, &degrees, 400.0, 400.0);
        for rect in placed.iter().flatten() {
            assert!(label_fits_view(*rect, 400.0, 400.0), "{rect:?}");
        }
        let shown: Vec<(usize, Rect)> = placed
            .iter()
            .enumerate()
            .filter_map(|(i, rect)| rect.map(|rect| (i, rect)))
            .collect();
        assert!(!shown.is_empty());
        for (a, (i, ra)) in shown.iter().enumerate() {
            for (j, rb) in shown.iter().skip(a + 1) {
                assert!(!rects_overlap(*ra, *rb, 0.0), "labels {i} and {j} overlap");
            }
            for (j, point) in screen.iter().enumerate() {
                if j != *i {
                    assert!(
                        !circle_hits_rect(point.x, point.y, radii[j], *ra),
                        "label {i} hits node {j}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_label_with_no_free_slot_is_hidden() {
        let screen = vec![Point { x: 20.0, y: 20.0 }, Point { x: 24.0, y: 22.0 }];
        let radii = vec![12.0, 12.0];
        let texts = vec![
            "Very long title here!!!!".into(),
            "Also a long title!!!!".into(),
        ];
        let placed = place_labels(&screen, &radii, &texts, &[1, 1], 40.0, 40.0);
        assert!(placed.iter().any(Option::is_none), "{placed:?}");
    }

    #[test]
    fn crowded_hub_labels_hide_every_blocking_neighbour() {
        // Mimir sits in a knot of nodes. The only open pocket is covered by
        // two lower-priority labels once those notes are named.
        let mut screen = vec![Point { x: 420.0, y: 360.0 }, Point { x: 468.0, y: 372.0 }];
        let mut radii = vec![16.0, 16.0];
        let mut texts = vec!["Mimir".into(), "Team workflow".into()];
        let mut degrees = vec![14, 14];
        for step in 0..16 {
            let angle = std::f32::consts::TAU * step as f32 / 16.0;
            screen.push(Point {
                x: 420.0 + angle.cos() * 46.0,
                y: 360.0 + angle.sin() * 46.0,
            });
            radii.push(12.0);
            texts.push(format!("Neighbour label {step}"));
            degrees.push(2);
        }
        // Two notes whose labels land in the pocket to the right of the ring.
        screen.push(Point { x: 560.0, y: 330.0 });
        screen.push(Point { x: 560.0, y: 390.0 });
        radii.push(10.0);
        radii.push(10.0);
        texts.push("Pocket label one".into());
        texts.push("Pocket label two".into());
        degrees.push(8);
        degrees.push(7);
        let mut edges = Vec::new();
        for step in 0..16 {
            let angle = std::f32::consts::TAU * step as f32 / 16.0;
            edges.push((
                420.0,
                360.0,
                420.0 + angle.cos() * 180.0,
                360.0 + angle.sin() * 180.0,
            ));
        }
        let placed = place_labels_limited(
            &screen,
            &radii,
            &texts,
            &degrees,
            1100.0,
            760.0,
            CHAR_W,
            &[],
            &edges,
            38,
        );
        for hub_index in [0usize, 1] {
            let hub = placed[hub_index]
                .as_ref()
                .unwrap_or_else(|| panic!("{} unlabeled", texts[hub_index]));
            assert_eq!(hub.text, texts[hub_index]);
            for other in placed.iter().flatten() {
                if other.text == hub.text {
                    continue;
                }
                assert!(
                    !rects_overlap(hub.rect, other.rect, 0.0),
                    "{} overlaps {}",
                    hub.text,
                    other.text
                );
            }
            for (index, point) in screen.iter().enumerate() {
                assert!(
                    !circle_hits_rect(point.x, point.y, radii[index], hub.rect),
                    "{} sits on node {index}",
                    hub.text
                );
            }
        }
    }

    #[test]
    fn eight_candidate_slots_are_distinct() {
        let slots = label_candidates(100.0, 100.0, 10.0, "Note");
        assert!((label_width("Mimir", CHAR_W) - (5.0 * 8.43 + 2.0)).abs() < 0.01);
        assert!(CHAR_W > 8.0);
        for i in 0..slots.len() {
            for j in i + 1..slots.len() {
                assert_ne!(slots[i], slots[j]);
            }
        }
    }
}
