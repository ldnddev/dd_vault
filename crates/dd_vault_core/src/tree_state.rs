//! Expand-in-place vault tree. Both the TUI and the desktop window use this.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::{walk_tree, FsNode, NodeKind, Vault};

#[derive(Clone, Debug)]
pub struct VisibleRow {
    pub rel: PathBuf,
    pub name: String,
    pub kind: NodeKind,
    pub prefix: String,
    pub depth: usize,
    pub expanded: bool,
    /// Parent label shown beside a filter result.
    pub hint: String,
    /// `●` on the open note, `•` on a collapsed folder that contains it.
    pub marker: Option<char>,
    /// The vault root row. It is not a directory on disk.
    pub root: bool,
}

#[derive(Clone, Debug)]
struct Place {
    expanded: BTreeSet<PathBuf>,
    selected: Option<PathBuf>,
    top: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct TreeState {
    pub roots: Vec<FsNode>,
    pub root_label: String,
    pub expanded: BTreeSet<PathBuf>,
    pub selected: usize,
    pub scroll: usize,
    /// Vault-relative path of the note open in the editor.
    pub open_rel: Option<PathBuf>,
    pub filter: String,
    pub filter_cursor: usize,
    pub filtering: bool,
    filter_anchor: Option<Place>,
}

impl Default for TreeState {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            root_label: "vault".into(),
            expanded: BTreeSet::new(),
            selected: 0,
            scroll: 0,
            open_rel: None,
            filter: String::new(),
            filter_cursor: 0,
            filtering: false,
            filter_anchor: None,
        }
    }
}

impl TreeState {
    pub fn load(vault: &Vault) -> Self {
        let mut tree = Self {
            roots: walk_tree(&vault.root).unwrap_or_default(),
            root_label: vault.name.clone(),
            ..Self::default()
        };
        if find_node(&tree.roots, Path::new("notes")).is_some_and(|node| node.is_dir()) {
            tree.expanded.insert(PathBuf::from("notes"));
            tree.select_rel(Path::new("notes"));
        }
        tree
    }

    pub fn reload(&mut self, vault: &Vault) {
        let keep = self.selected_rel();
        let open = self.open_rel.clone();
        self.roots = walk_tree(&vault.root).unwrap_or_default();
        self.root_label = vault.name.clone();
        self.expanded
            .retain(|path| find_node(&self.roots, path).is_some_and(|node| node.is_dir()));
        if let Some(rel) = open {
            if find_node(&self.roots, &rel).is_some() {
                self.open_rel = Some(rel);
            } else {
                self.open_rel = None;
            }
        }
        if let Some(rel) = keep {
            self.select_rel(&rel);
        } else {
            self.selected = self.selected.min(self.visible().len().saturating_sub(1));
        }
    }

    pub fn visible(&self) -> Vec<VisibleRow> {
        if !self.filter.is_empty() {
            let mut out = Vec::new();
            collect_matches(&self.roots, &self.filter, &mut out);
            out.sort_by(|a, b| {
                let dir_a = a.kind == NodeKind::Dir;
                let dir_b = b.kind == NodeKind::Dir;
                dir_b.cmp(&dir_a).then_with(|| {
                    a.name
                        .to_lowercase()
                        .cmp(&b.name.to_lowercase())
                        .then_with(|| a.rel.cmp(&b.rel))
                })
            });
            assign_hints(&mut out);
            return out;
        }
        let mut out = vec![self.root_row()];
        walk_visible(
            &self.roots,
            1,
            &self.expanded,
            self.open_rel.as_deref(),
            &mut out,
        );
        out
    }

    pub fn shape_key(&self) -> String {
        self.expanded
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn expanded_list(&self) -> Vec<String> {
        self.expanded
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }

    pub fn top_rel(&self) -> Option<PathBuf> {
        self.visible().get(self.scroll).map(|row| row.rel.clone())
    }

    /// Replace expansion, selection, and scroll. Missing paths are ignored.
    pub fn restore_place(
        &mut self,
        expanded: &[String],
        selected: Option<&str>,
        top: Option<&str>,
    ) {
        self.expanded = expanded
            .iter()
            .map(PathBuf::from)
            .filter(|path| find_node(&self.roots, path).is_some_and(|node| node.is_dir()))
            .collect();
        if let Some(rel) = selected {
            self.select_rel(Path::new(rel));
        }
        if let Some(rel) = top {
            self.scroll_to_path(Path::new(rel));
        }
    }

    pub fn find_file(&self, name: &str) -> Option<PathBuf> {
        fn walk(nodes: &[FsNode], want: &str) -> Option<PathBuf> {
            let want_stem = want.trim_end_matches(".md");
            for node in nodes {
                if node.kind != NodeKind::Dir {
                    let stem = node.name.trim_end_matches(".md");
                    if node.name == want || stem.eq_ignore_ascii_case(want_stem) {
                        return Some(node.rel.clone());
                    }
                }
                if let Some(found) = walk(&node.children, want) {
                    return Some(found);
                }
            }
            None
        }
        walk(&self.roots, name)
    }

    pub fn selected_rel(&self) -> Option<PathBuf> {
        self.visible().get(self.selected).map(|row| row.rel.clone())
    }

    pub fn selected_row(&self) -> Option<VisibleRow> {
        self.visible().get(self.selected).cloned()
    }

    pub fn select_rel(&mut self, rel: &Path) {
        let rows = self.visible();
        if let Some(index) = rows.iter().position(|row| row.rel == rel) {
            self.selected = index;
        } else {
            self.selected = self.selected.min(rows.len().saturating_sub(1));
        }
    }

    pub fn move_by(&mut self, delta: i32) {
        let n = self.visible().len();
        if n == 0 {
            self.selected = 0;
            return;
        }
        let next = self.selected as i32 + delta;
        self.selected = next.clamp(0, n as i32 - 1) as usize;
    }

    pub fn jump_home(&mut self) {
        self.selected = 0;
    }

    pub fn jump_end(&mut self) {
        let n = self.visible().len();
        self.selected = n.saturating_sub(1);
    }

    pub fn ensure_visible(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        }
        if self.selected >= self.scroll + height {
            self.scroll = self.selected + 1 - height;
        }
        let max_scroll = self.visible().len().saturating_sub(height);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }

    /// `l` / Right. Expand a closed folder. On an open folder, select its first child.
    pub fn enter(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.root || (row.kind == NodeKind::Dir && row.expanded) {
            self.descend();
            return;
        }
        if row.kind == NodeKind::Dir {
            self.expanded.insert(row.rel);
        }
    }

    /// `h` / Left. Collapse an open folder. Otherwise select its parent.
    /// A filter cancels instead of moving.
    pub fn leave(&mut self) {
        if self.filtering || !self.filter.is_empty() {
            self.cancel_filter();
            return;
        }
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.root {
            return;
        }
        if row.kind == NodeKind::Dir && row.expanded {
            self.expanded.remove(&row.rel);
            return;
        }
        let parent = row
            .rel
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        self.select_rel(&parent);
    }

    /// Enter toggles a folder. The root stays open and moves to its first child.
    pub fn toggle_selected(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        if row.root {
            self.descend();
            return;
        }
        if row.kind != NodeKind::Dir {
            return;
        }
        if self.expanded.contains(&row.rel) {
            self.expanded.remove(&row.rel);
        } else {
            self.expanded.insert(row.rel);
        }
    }

    pub fn toggle_at(&mut self, index: usize) {
        let n = self.visible().len();
        if index >= n {
            return;
        }
        self.selected = index;
        self.toggle_selected();
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.selected = 0;
        self.scroll = 0;
    }

    /// Expand to the open note and select it. No-op when nothing is open.
    pub fn reveal_open(&mut self) {
        let Some(rel) = self.open_rel.clone() else {
            return;
        };
        self.expand_ancestors(&rel);
        self.select_rel(&rel);
    }

    /// Remember which note is open and expand its parents. Selection stays put.
    pub fn mark_open(&mut self, rel: &Path) {
        self.expand_ancestors(rel);
        self.open_rel = Some(rel.to_path_buf());
    }

    /// Expand parents, select `rel`, and move the open-note marker.
    pub fn reveal(&mut self, rel: &Path) {
        self.mark_open(rel);
        self.select_rel(rel);
    }

    /// Expand parents and select `rel` without moving the open-note marker.
    pub fn follow(&mut self, rel: &Path) {
        self.expand_ancestors(rel);
        self.select_rel(rel);
    }

    pub fn begin_filter(&mut self) {
        if self.filter_anchor.is_none() {
            self.filter_anchor = Some(Place {
                expanded: self.expanded.clone(),
                selected: self.selected_rel(),
                top: self.top_rel(),
            });
        }
        self.filtering = true;
    }

    pub fn cancel_filter(&mut self) {
        let place = self.filter_anchor.take();
        self.filter.clear();
        self.filter_cursor = 0;
        self.filtering = false;
        if let Some(place) = place {
            self.expanded = place.expanded;
            self.scroll = 0;
            if let Some(rel) = place.selected {
                self.select_rel(&rel);
            }
            if let Some(rel) = place.top {
                self.scroll_to_path(&rel);
            }
        }
    }

    pub fn dismiss_filter(&mut self) {
        self.filter.clear();
        self.filter_cursor = 0;
        self.filtering = false;
        self.filter_anchor = None;
    }

    /// Leave the filter on the highlighted row.
    /// A folder is expanded and selected. A file is returned so the caller can open it.
    /// The vault root just closes the filter.
    pub fn accept_filter(&mut self) -> Option<PathBuf> {
        let row = self.selected_row();
        let place = self.filter_anchor.take();
        self.filter.clear();
        self.filter_cursor = 0;
        self.filtering = false;
        if let Some(place) = place {
            self.expanded = place.expanded;
        }
        let row = row?;
        if row.root {
            return None;
        }
        let rel = row.rel;
        let is_dir = row.kind == NodeKind::Dir;
        self.expand_ancestors(&rel);
        if is_dir {
            self.expanded.insert(rel.clone());
            self.select_rel(&rel);
            None
        } else {
            Some(rel)
        }
    }

    /// Create inside a selected folder, or beside a selected file.
    /// The vault root creates at the top level.
    pub fn parent_rel_for_new(&self) -> PathBuf {
        let Some(row) = self.selected_row() else {
            return PathBuf::new();
        };
        if row.root || row.kind == NodeKind::Dir {
            return row.rel;
        }
        row.rel
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    fn descend(&mut self) {
        let rows = self.visible();
        let Some(row) = rows.get(self.selected) else {
            return;
        };
        let next = self.selected + 1;
        if rows.get(next).is_some_and(|child| child.depth > row.depth) {
            self.selected = next;
        }
    }

    fn expand_ancestors(&mut self, rel: &Path) {
        let mut acc = PathBuf::new();
        let Some(parent) = rel.parent() else {
            return;
        };
        if parent.as_os_str().is_empty() {
            return;
        }
        for component in parent.components() {
            acc.push(component);
            if find_node(&self.roots, &acc).is_some_and(|node| node.is_dir()) {
                self.expanded.insert(acc.clone());
            }
        }
    }

    fn scroll_to_path(&mut self, rel: &Path) {
        let rows = self.visible();
        if let Some(index) = rows.iter().position(|row| row.rel == rel) {
            self.scroll = index;
        }
    }

    fn root_row(&self) -> VisibleRow {
        VisibleRow {
            rel: PathBuf::new(),
            name: self.root_label.clone(),
            kind: NodeKind::Dir,
            prefix: " ▾ ".to_string(),
            depth: 0,
            expanded: true,
            hint: String::new(),
            marker: None,
            root: true,
        }
    }
}

fn walk_visible(
    nodes: &[FsNode],
    depth: usize,
    expanded: &BTreeSet<PathBuf>,
    open: Option<&Path>,
    out: &mut Vec<VisibleRow>,
) {
    for node in nodes {
        let is_dir = node.is_dir();
        let is_open = is_dir && expanded.contains(&node.rel);
        let contains = open.is_some_and(|path| path.starts_with(&node.rel) && path != node.rel);
        let marker = if !is_dir && open == Some(node.rel.as_path()) {
            Some('●')
        } else if is_dir && !is_open && contains {
            Some('•')
        } else {
            None
        };
        out.push(row_for(node, depth, is_open, marker));
        if is_open {
            walk_visible(&node.children, depth + 1, expanded, open, out);
        }
    }
}

fn row_for(node: &FsNode, depth: usize, expanded: bool, marker: Option<char>) -> VisibleRow {
    let mut name = node.name.clone();
    if node.is_dir() && !name.ends_with('/') {
        name.push('/');
    }
    VisibleRow {
        rel: node.rel.clone(),
        name,
        kind: node.kind,
        prefix: row_prefix(depth, node.is_dir(), expanded, marker),
        depth,
        expanded,
        hint: String::new(),
        marker,
        root: false,
    }
}

fn row_prefix(depth: usize, is_dir: bool, expanded: bool, marker: Option<char>) -> String {
    let indent = "  ".repeat(depth);
    let mark = marker.unwrap_or(' ');
    let glyph = if is_dir {
        if expanded {
            "▾ "
        } else {
            "▸ "
        }
    } else {
        "  "
    };
    format!("{indent}{mark}{glyph}")
}

fn collect_matches(nodes: &[FsNode], query: &str, out: &mut Vec<VisibleRow>) {
    let query = query.to_lowercase();
    for node in nodes {
        let rel = node.rel.display().to_string().to_lowercase();
        if node.name.to_lowercase().contains(&query) || rel.contains(&query) {
            out.push(row_for(node, 0, false, None));
        }
        if node.is_dir() {
            collect_matches(&node.children, &query, out);
        }
    }
}

fn assign_hints(rows: &mut [VisibleRow]) {
    let mut full = false;
    loop {
        let mut seen = BTreeSet::new();
        let mut clash = false;
        for row in rows.iter() {
            let hint = parent_hint(&row.rel, full);
            if !seen.insert((row.name.clone(), hint)) {
                clash = true;
                break;
            }
        }
        if !clash || full {
            break;
        }
        full = true;
    }
    for row in rows.iter_mut() {
        row.hint = parent_hint(&row.rel, full);
        row.prefix = "  ".to_string();
        row.marker = None;
    }
}

fn parent_hint(rel: &Path, full: bool) -> String {
    let Some(parent) = rel.parent().filter(|path| !path.as_os_str().is_empty()) else {
        return "/".to_string();
    };
    if full {
        return format!("{}/", parent.display());
    }
    parent
        .file_name()
        .map(|name| format!("{}/", name.to_string_lossy()))
        .unwrap_or_else(|| "/".to_string())
}

fn find_node<'a>(nodes: &'a [FsNode], rel: &Path) -> Option<&'a FsNode> {
    if rel.as_os_str().is_empty() {
        return None;
    }
    for node in nodes {
        if node.rel == rel {
            return Some(node);
        }
        if node.is_dir() && rel.starts_with(&node.rel) {
            if let Some(found) = find_node(&node.children, rel) {
                return Some(found);
            }
        }
    }
    None
}

/// Columns left for a row label after the 2-column marker and an optional scrollbar.
pub fn name_column_budget(inner_width: u16, inner_height: u16, rows: usize) -> usize {
    let scroll = if inner_height > 0 && rows > inner_height as usize {
        1
    } else {
        0
    };
    inner_width.saturating_sub(2).saturating_sub(scroll) as usize
}

/// Keep the start of `name` and a short tail (the extension, when there is one).
pub fn middle_ellipsis(name: &str, width: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if width == 0 {
        return String::new();
    }
    if chars.len() <= width {
        return name.to_string();
    }
    if width == 1 {
        return "…".to_string();
    }
    let suffix = extension_len(&chars);
    let preferred = 8.max(suffix);
    let max_right = width - 2;
    let mut right = preferred.min(max_right);
    if suffix > 0 && right < suffix && suffix <= max_right {
        right = suffix;
    }
    if right + 1 >= width {
        let mut out: String = chars.iter().take(width - 1).collect();
        out.push('…');
        return out;
    }
    let left = width - 1 - right;
    let mut out: String = chars.iter().take(left).collect();
    out.push('…');
    out.extend(chars[chars.len() - right..].iter());
    out
}

fn extension_len(chars: &[char]) -> usize {
    if chars.last() == Some(&'/') {
        return 1;
    }
    match chars.iter().rposition(|c| *c == '.') {
        Some(dot) if dot > 0 => chars.len() - dot,
        _ => 0,
    }
}

/// Shorten `text` from the left. A tail that contains `/` starts at that segment.
pub fn left_ellipsis(text: &str, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if width == 0 {
        return String::new();
    }
    if chars.len() <= width {
        return text.to_string();
    }
    if width == 1 {
        return "…".to_string();
    }
    let start = chars.len() - (width - 1);
    let snap = chars[start..]
        .iter()
        .position(|c| *c == '/')
        .filter(|i| *i > 0)
        .unwrap_or(0);
    let mut out = String::from("…");
    out.extend(chars[start + snap..].iter());
    out
}

/// Pane title. `count` is `None` when no vault is open.
/// `clipped_rel` is the selected path when its label does not fit in the row.
pub fn tree_title_text(
    label: &str,
    filter: &str,
    clipped_rel: Option<&str>,
    count: Option<usize>,
    width: usize,
) -> String {
    if width == 0 {
        return String::new();
    }
    let count_s = match count {
        Some(n) => format!(" ({n})"),
        None => String::new(),
    };
    let filter_s = if filter.is_empty() {
        String::new()
    } else {
        format!(" /{filter}")
    };
    let body = if let Some(rel) = clipped_rel {
        format!("{label}{filter_s} · {rel}")
    } else {
        format!("{label}{filter_s}")
    };
    let raw = format!(" {body}{count_s} ");
    if raw.chars().count() <= width {
        return raw;
    }
    let suffix = format!("{count_s} ");
    let suffix_len = suffix.chars().count();
    if suffix_len >= width {
        return left_ellipsis(raw.trim(), width);
    }
    let body_room = (width - suffix_len).saturating_sub(1);
    format!(" {}{suffix}", left_ellipsis(&body, body_room))
}

/// Shown when a filter matches nothing.
pub const FILTER_EMPTY: &str = "No matching files or folders · Esc to return";

/// Columns to draw while the tree is focused.
///
/// `resting` is the saved or automatic split. The result never shrinks that.
/// Below 80 columns, or when widening is off, the tree stays at `resting`.
pub fn focused_tree_cols(body: u16, resting: u16, widen: bool) -> u16 {
    if !widen || body < 80 {
        return resting;
    }
    let aim = u16::try_from((u32::from(body) * 40) / 100).unwrap_or(resting);
    let room = body.saturating_sub(48);
    resting.max(aim.min(56).min(room))
}

/// Text shown for one row inside `width` columns, prefix included.
pub fn row_label(row: &VisibleRow, width: usize) -> String {
    let prefix_cols = row.prefix.chars().count();
    let room = width.saturating_sub(prefix_cols);
    let body = if row.hint.is_empty() {
        row.name.clone()
    } else {
        format!("{}  {}", row.name, row.hint)
    };
    format!("{}{}", row.prefix, middle_ellipsis(&body, room.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, rel: &str, children: Vec<FsNode>) -> FsNode {
        FsNode {
            name: name.into(),
            rel: PathBuf::from(rel),
            kind: NodeKind::Dir,
            children,
        }
    }

    fn file(name: &str, rel: &str) -> FsNode {
        FsNode {
            name: name.into(),
            rel: PathBuf::from(rel),
            kind: NodeKind::File,
            children: Vec::new(),
        }
    }

    fn sample() -> TreeState {
        let mut tree = TreeState {
            root_label: "vault".into(),
            roots: vec![
                dir(
                    "notes",
                    "notes",
                    vec![
                        dir(
                            "projects",
                            "notes/projects",
                            vec![
                                dir(
                                    "Atlas",
                                    "notes/projects/Atlas",
                                    vec![file("Plan.md", "notes/projects/Atlas/Plan.md")],
                                ),
                                dir(
                                    "Beacon",
                                    "notes/projects/Beacon",
                                    vec![file("Plan.md", "notes/projects/Beacon/Plan.md")],
                                ),
                            ],
                        ),
                        file("hello.md", "notes/hello.md"),
                    ],
                ),
                dir("assets", "assets", vec![]),
            ],
            ..TreeState::default()
        };
        tree.expanded.insert(PathBuf::from("notes"));
        tree
    }

    fn names(tree: &TreeState) -> Vec<String> {
        tree.visible().into_iter().map(|row| row.name).collect()
    }

    #[test]
    fn notes_start_open_and_assets_stay_closed() {
        let tree = sample();
        let names = names(&tree);
        assert!(names.iter().any(|name| name == "vault"));
        assert!(names.iter().any(|name| name == "notes/"));
        assert!(names.iter().any(|name| name == "hello.md"));
        assert!(names.iter().any(|name| name == "projects/"));
        assert!(!names.iter().any(|name| name == "Plan.md"));
        assert!(names.iter().any(|name| name == "assets/"));
        assert!(!names.iter().any(|name| name == ".."));
    }

    #[test]
    fn right_descends_and_left_collapses() {
        let mut tree = sample();
        tree.select_rel(Path::new("notes"));
        tree.enter();
        assert_eq!(
            tree.selected_rel().as_deref(),
            Some(Path::new("notes/projects"))
        );
        tree.leave();
        assert!(tree.expanded.contains(Path::new("notes")));
        tree.select_rel(Path::new("notes"));
        tree.leave();
        assert!(!tree.expanded.contains(Path::new("notes")));
        assert!(!names(&tree).iter().any(|name| name == "hello.md"));
        assert!(names(&tree).iter().any(|name| name == "assets/"));
    }

    #[test]
    fn reveal_keeps_the_other_branch_and_marks_the_note() {
        let mut tree = sample();
        tree.expanded.insert(PathBuf::from("notes/projects"));
        tree.expanded.insert(PathBuf::from("notes/projects/Atlas"));
        tree.reveal(Path::new("notes/projects/Beacon/Plan.md"));
        let rows = tree.visible();
        assert!(rows.iter().any(|row| row.name == "Atlas/"));
        assert!(rows
            .iter()
            .any(|row| { row.rel.ends_with("Beacon/Plan.md") && row.marker == Some('●') }));
        assert_eq!(
            tree.selected_rel().as_deref(),
            Some(Path::new("notes/projects/Beacon/Plan.md"))
        );
        tree.leave();
        tree.leave();
        let collapsed = tree
            .visible()
            .into_iter()
            .find(|row| row.name == "Beacon/")
            .expect("beacon");
        assert_eq!(collapsed.marker, Some('•'));
    }

    #[test]
    fn filter_distinguishes_two_plans_and_cancel_restores() {
        let mut tree = sample();
        tree.expanded.insert(PathBuf::from("notes/projects"));
        tree.select_rel(Path::new("notes/projects"));
        let top = tree.top_rel();
        tree.begin_filter();
        tree.filter = "plan".into();
        let rows = tree.visible();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.name == "Plan.md"));
        let hints: Vec<_> = rows.iter().map(|row| row.hint.as_str()).collect();
        assert!(hints.contains(&"Atlas/"), "{hints:?}");
        assert!(hints.contains(&"Beacon/"), "{hints:?}");
        tree.cancel_filter();
        assert!(tree.filter.is_empty());
        assert_eq!(
            tree.selected_rel().as_deref(),
            Some(Path::new("notes/projects"))
        );
        assert_eq!(tree.top_rel(), top);
        assert!(tree.expanded.contains(Path::new("notes/projects")));
    }

    #[test]
    fn accept_filter_opens_the_folder_without_dropping_atlas() {
        let mut tree = sample();
        tree.expanded.insert(PathBuf::from("notes/projects/Atlas"));
        tree.begin_filter();
        tree.filter = "beacon".into();
        tree.selected = 0;
        assert!(tree.accept_filter().is_none());
        assert!(tree.expanded.contains(Path::new("notes/projects/Beacon")));
        assert!(tree.expanded.contains(Path::new("notes/projects/Atlas")));
        assert_eq!(
            tree.selected_rel().as_deref(),
            Some(Path::new("notes/projects/Beacon"))
        );
    }

    #[test]
    fn focused_width_follows_the_table_and_never_shrinks() {
        assert_eq!(focused_tree_cols(80, 20, true), 32);
        assert_eq!(focused_tree_cols(120, 30, true), 48);
        assert_eq!(focused_tree_cols(160, 32, true), 56);
        assert_eq!(focused_tree_cols(120, 50, true), 50);
        assert_eq!(focused_tree_cols(120, 30, false), 30);
        assert_eq!(focused_tree_cols(79, 16, true), 16);
    }
}
