//! Move one file inside the vault and keep the links that name it.
//!
//! A child of `shell`. The parent calls the `pub(super)` methods. The drag
//! record stays private so a click and a drag cannot be confused.

use std::path::{Path, PathBuf};
use std::time::Instant;

use dd_vault_core::{
    DragPlace, MoveError, MovePlan, NodeKind, OpenDraft, apply_move, drag_started, filter_folders,
    folder_label, hover_ready, plan_move, undo_move, vault_folders,
};
use gpui::{point, px};

use crate::keys::KeyPress;

use super::{
    Confirm, Effect, Overlay, PromptKind, Shell, edit_line, list_delta, move_selected, reload_tree,
};

pub(super) struct FileDrag {
    from: PathBuf,
    origin_x: f32,
    origin_y: f32,
    pointer_x: f32,
    pointer_y: f32,
    active: bool,
    open_on_release: bool,
    place: DragPlace,
    hover_rel: Option<PathBuf>,
    hover_at: Option<Instant>,
}

impl Shell {
    pub(super) fn begin_move(&mut self) -> Effect {
        let Some(row) = self.open.as_ref().and_then(|open| open.tree.selected_row()) else {
            self.status = Some("Select a file to move".into());
            return Effect::None;
        };
        if row.root || row.kind == NodeKind::Dir {
            self.status = Some("Move one file at a time".into());
            return Effect::None;
        }
        self.open_move_picker(row.rel);
        Effect::None
    }

    pub(super) fn arm_file_drag(&mut self, from: PathBuf, x: f32, y: f32, open_on_release: bool) {
        let Some(open) = &self.open else {
            return;
        };
        let place = DragPlace {
            expanded: open.tree.expanded.clone(),
            scroll: open.tree.scroll,
        };
        self.drop_rel = None;
        self.file_drag = Some(FileDrag {
            from,
            origin_x: x,
            origin_y: y,
            pointer_x: x,
            pointer_y: y,
            active: false,
            open_on_release,
            place,
            hover_rel: None,
            hover_at: None,
        });
    }

    pub(super) fn drag_file(&mut self, x: f32, y: f32) {
        let from = {
            let Some(drag) = &mut self.file_drag else {
                return;
            };
            drag.pointer_x = x;
            drag.pointer_y = y;
            if !drag.active && !drag_started(x - drag.origin_x, y - drag.origin_y) {
                return;
            }
            drag.active = true;
            drag.open_on_release = false;
            drag.from.clone()
        };
        self.tree_click = None;
        self.scroll_drag_edge(y);
        self.aim_drop(x, y, &from);
    }

    pub(super) fn finish_file_drag(&mut self) {
        let Some(drag) = self.file_drag.take() else {
            return;
        };
        let dest = self.drop_rel.take();
        if drag.active {
            if let Some(dest) = dest {
                self.preview_move(drag.from, dest, None);
            } else {
                self.restore_drag_place(drag.place);
            }
            return;
        }
        if drag.open_on_release {
            self.activate_tree();
        }
    }

    pub(super) fn cancel_file_drag(&mut self) {
        if let Some(drag) = self.file_drag.take()
            && drag.active
        {
            self.restore_drag_place(drag.place);
        }
        self.drop_rel = None;
    }

    pub(super) fn dragging_file(&self) -> bool {
        self.file_drag.as_ref().is_some_and(|drag| drag.active)
    }

    pub(super) fn drag_label(&self) -> Option<(String, f32, f32)> {
        let drag = self.file_drag.as_ref()?;
        if !drag.active {
            return None;
        }
        let name = drag
            .from
            .file_name()
            .map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_else(|| drag.from.display().to_string());
        let text = match &self.drop_rel {
            Some(dest) => format!("{name}  {}", folder_label(dest)),
            None => name,
        };
        Some((text, drag.pointer_x, drag.pointer_y))
    }

    pub(super) fn right_click_file(&mut self, x: f32, y: f32) {
        if self.modal_up() {
            return;
        }
        if self.file_drag.is_some() {
            self.cancel_file_drag();
            return;
        }
        let Some((index, rel, root, kind)) = self.tree_row_at(x, y) else {
            return;
        };
        if let Some(open) = &mut self.open {
            open.pane_tree = true;
            open.focus_preview = false;
            open.tree.selected = index;
        }
        if root || kind == NodeKind::Dir {
            return;
        }
        self.overlay = Some(Overlay::FileMenu { rel });
    }

    pub(super) fn handle_move_key(&mut self, press: KeyPress<'_>) {
        if press.key == "escape" {
            self.overlay = None;
            return;
        }
        if press.key == "enter" || press.key == "return" {
            self.accept_move_dest();
            return;
        }
        if let Some(delta) = list_delta(press) {
            let len = match &self.overlay {
                Some(Overlay::MoveTo { query, folders, .. }) => {
                    filter_folders(folders, query).len()
                }
                _ => return,
            };
            if let Some(Overlay::MoveTo { selected, .. }) = &mut self.overlay {
                move_selected(selected, len, delta);
            }
            return;
        }
        if let Some(Overlay::MoveTo {
            query,
            cursor,
            selected,
            ..
        }) = &mut self.overlay
            && edit_line(query, cursor, press, false)
        {
            *selected = 0;
        }
    }

    pub(super) fn handle_file_menu(&mut self, press: KeyPress<'_>) {
        if press.key == "escape" {
            self.overlay = None;
            return;
        }
        if press.key == "enter" || press.key == "return" {
            self.begin_move_from_menu();
        }
    }

    pub(super) fn accept_move_dest(&mut self) {
        let Some((from, dest)) = (match &self.overlay {
            Some(Overlay::MoveTo {
                from,
                query,
                selected,
                folders,
                ..
            }) => {
                let hits = filter_folders(folders, query);
                hits.get(*selected)
                    .cloned()
                    .map(|dest| (from.clone(), dest))
            }
            _ => None,
        }) else {
            self.status = Some("Choose a folder".into());
            return;
        };
        self.preview_move(from, dest, None);
    }

    pub(super) fn begin_move_from_menu(&mut self) {
        let Some(rel) = (match &self.overlay {
            Some(Overlay::FileMenu { rel }) => Some(rel.clone()),
            _ => None,
        }) else {
            return;
        };
        self.overlay = None;
        self.open_move_picker(rel);
    }

    pub(super) fn apply_planned_move(&mut self) {
        let Some(plan) = (match &self.confirm {
            Some(Confirm::MoveReady { plan, .. } | Confirm::MoveReview { plan, .. }) => {
                Some(plan.clone())
            }
            _ => None,
        }) else {
            return;
        };
        let Some(root) = self.open.as_ref().map(|open| open.vault.root.clone()) else {
            self.confirm = None;
            return;
        };
        let drafts = self.open_drafts();
        match apply_move(&root, &plan, &drafts) {
            Ok(applied) => self.finish_applied(&plan, applied),
            Err(MoveError::Stale { rel }) => self.rebuild_move_preview(&plan, &root, &rel),
            Err(MoveError::Collision { dest }) => {
                self.show_collision(plan.from, plan.dest_dir, dest);
            }
            Err(MoveError::SamePlace) => {
                self.confirm = None;
                self.status = Some("Already in this folder".into());
            }
            Err(err) => {
                self.confirm = None;
                self.status = Some(err.to_string());
            }
        }
    }

    pub(super) fn review_planned_move(&mut self) {
        let Some(plan) = self.ready_plan() else {
            return;
        };
        let message = format!("{}\n\n{}", plan.summary(), plan.review_text());
        self.confirm = Some(Confirm::MoveReview { plan, message });
    }

    pub(super) fn back_to_summary(&mut self) {
        let Some(plan) = self.ready_plan() else {
            return;
        };
        let message = plan.summary();
        self.confirm = Some(Confirm::MoveReady { plan, message });
    }

    pub(super) fn begin_move_rename(&mut self) {
        let Some((from, dest_dir)) = (match &self.confirm {
            Some(Confirm::MoveCollision { from, dest_dir, .. }) => {
                Some((from.clone(), dest_dir.clone()))
            }
            _ => None,
        }) else {
            return;
        };
        let draft = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cursor = draft.chars().count();
        self.confirm = None;
        self.overlay = Some(Overlay::Prompt {
            kind: PromptKind::MoveRename { from, dest_dir },
            draft,
            cursor,
        });
    }

    pub(super) fn reopen_move_picker(&mut self) {
        let Some(from) = (match &self.confirm {
            Some(Confirm::MoveCollision { from, .. }) => Some(from.clone()),
            _ => None,
        }) else {
            return;
        };
        self.confirm = None;
        self.open_move_picker(from);
    }

    pub(super) fn retry_blocked(&mut self) {
        let Some(plan) = (match &self.confirm {
            Some(Confirm::MoveBlocked { plan, .. }) => Some(plan.clone()),
            _ => None,
        }) else {
            return;
        };
        self.preview_move(plan.from, plan.dest_dir, Some(plan.file_name));
    }

    pub(super) fn undo_last_move(&mut self) {
        let Some(undo) = self.undo_move.clone() else {
            self.status = Some("Nothing to undo".into());
            return;
        };
        let Some(root) = self.open.as_ref().map(|open| open.vault.root.clone()) else {
            return;
        };
        let drafts = self.open_drafts();
        match undo_move(&root, &undo, &drafts) {
            Ok(updates) => {
                let open_before = self.open.as_ref().and_then(|open| open.editor.rel.clone());
                let was_dirty = self.open.as_ref().is_some_and(|open| open.editor.dirty);
                self.remap_open_paths(&undo.to, &undo.from);
                self.apply_draft_update(open_before.as_deref(), was_dirty, &updates);
                if let Some(rel) = self.open.as_ref().and_then(|open| open.editor.rel.clone()) {
                    self.remember_disk(Path::new(&rel));
                }
                self.undo_move = None;
                self.confirm = None;
                self.overlay = None;
                if let Some(open) = &mut self.open {
                    reload_tree(open);
                    open.tree.follow(&undo.from);
                    open.pane_tree = true;
                    open.focus_preview = false;
                }
                self.preview_cache = None;
                self.refresh_git();
                self.queue_reindex();
                self.persist();
                let name = undo
                    .from
                    .file_name()
                    .map(|part| part.to_string_lossy().into_owned())
                    .unwrap_or_else(|| undo.from.display().to_string());
                self.status = Some(format!("Undid the move of {name}"));
            }
            Err(err) => self.status = Some(err.to_string()),
        }
    }

    pub(super) fn submit_move_rename(&mut self, from: PathBuf, dest_dir: PathBuf, draft: &str) {
        let trimmed = draft.trim();
        if trimmed.is_empty() || trimmed.ends_with('/') {
            self.status = Some("Move one file at a time".into());
            return;
        }
        let name = if trimmed.contains('.') {
            trimmed.to_string()
        } else {
            format!("{trimmed}.md")
        };
        if let Err(err) = dd_vault_core::validate_entry_name(&name) {
            self.status = Some(err.to_string());
            return;
        }
        self.preview_move(from, dest_dir, Some(name));
    }

    fn open_move_picker(&mut self, from: PathBuf) {
        let Some(root) = self.open.as_ref().map(|open| open.vault.root.clone()) else {
            self.status = Some("Open a vault first".into());
            return;
        };
        match vault_folders(&root) {
            Ok(folders) => {
                self.confirm = None;
                self.overlay = Some(Overlay::MoveTo {
                    from,
                    query: String::new(),
                    cursor: 0,
                    selected: 0,
                    folders,
                });
            }
            Err(err) => self.status = Some(err.to_string()),
        }
    }

    fn preview_move(&mut self, from: PathBuf, dest_dir: PathBuf, new_name: Option<String>) {
        let Some(root) = self.open.as_ref().map(|open| open.vault.root.clone()) else {
            self.overlay = None;
            self.confirm = None;
            return;
        };
        match plan_move(&root, &from, &dest_dir, new_name.as_deref()) {
            Ok(plan) if plan.blocked() => self.show_blocked(plan),
            Ok(plan) if plan.notes.is_empty() => {
                let message = plan.summary();
                self.overlay = None;
                self.confirm = Some(Confirm::MoveReady {
                    plan: plan.clone(),
                    message,
                });
                self.apply_planned_move();
            }
            Ok(plan) => {
                let message = plan.summary();
                self.overlay = None;
                self.confirm = Some(Confirm::MoveReady { plan, message });
            }
            Err(MoveError::SamePlace) => {
                self.overlay = None;
                self.confirm = None;
                self.status = Some("Already in this folder".into());
            }
            Err(MoveError::Collision { dest }) => self.show_collision(from, dest_dir, dest),
            Err(err) => {
                self.overlay = None;
                self.confirm = None;
                self.status = Some(err.to_string());
            }
        }
    }

    fn rebuild_move_preview(&mut self, plan: &MovePlan, root: &Path, rel: &Path) {
        let prefix = format!("{} changed. The preview was rebuilt.", rel.display());
        match plan_move(root, &plan.from, &plan.dest_dir, Some(&plan.file_name)) {
            Ok(next) if next.blocked() => self.show_blocked(next),
            Ok(next) => {
                let message = format!("{prefix}\n{}", next.summary());
                self.overlay = None;
                self.confirm = Some(Confirm::MoveReady {
                    plan: next,
                    message,
                });
            }
            Err(MoveError::Collision { dest }) => {
                self.show_collision(plan.from.clone(), plan.dest_dir.clone(), dest);
            }
            Err(MoveError::SamePlace) => {
                self.overlay = None;
                self.confirm = None;
                self.status = Some("Already in this folder".into());
            }
            Err(err) => {
                self.overlay = None;
                self.confirm = None;
                self.status = Some(err.to_string());
            }
        }
    }

    fn show_blocked(&mut self, plan: MovePlan) {
        let message = plan.blocked_text();
        self.overlay = None;
        self.confirm = Some(Confirm::MoveBlocked { plan, message });
    }

    fn show_collision(&mut self, from: PathBuf, dest_dir: PathBuf, dest: PathBuf) {
        let message = format!(
            "{} already exists.\nRename and move, choose another folder, or cancel.",
            dest.display()
        );
        self.overlay = None;
        self.confirm = Some(Confirm::MoveCollision {
            from,
            dest_dir,
            message,
        });
    }

    fn ready_plan(&self) -> Option<MovePlan> {
        match &self.confirm {
            Some(Confirm::MoveReady { plan, .. } | Confirm::MoveReview { plan, .. }) => {
                Some(plan.clone())
            }
            _ => None,
        }
    }

    fn finish_applied(&mut self, plan: &MovePlan, applied: dd_vault_core::AppliedMove) {
        let open_before = self.open.as_ref().and_then(|open| open.editor.rel.clone());
        let was_dirty = self.open.as_ref().is_some_and(|open| open.editor.dirty);
        self.remap_open_paths(&plan.from, &plan.to);
        self.apply_draft_update(open_before.as_deref(), was_dirty, &applied.drafts);
        if let Some(rel) = self.open.as_ref().and_then(|open| open.editor.rel.clone()) {
            self.remember_disk(Path::new(&rel));
        }
        self.undo_move = Some(applied.undo);
        self.confirm = None;
        self.overlay = None;
        if let Some(open) = &mut self.open {
            reload_tree(open);
            open.tree.follow(&plan.to);
            open.pane_tree = true;
            open.focus_preview = false;
        }
        self.preview_cache = None;
        self.refresh_git();
        self.queue_reindex();
        self.persist();
        self.status = Some(format!("{} · Undo move", plan.toast()));
    }

    fn apply_draft_update(
        &mut self,
        open_before: Option<&str>,
        was_dirty: bool,
        updates: &[dd_vault_core::DraftUpdate],
    ) {
        let Some(update) = updates
            .iter()
            .find(|item| open_before.is_some_and(|rel| Path::new(rel) == item.path_before))
        else {
            return;
        };
        let Some(open) = &mut self.open else {
            return;
        };
        open.editor.splice_document(&update.text);
        if update.wrote_disk && !was_dirty {
            open.editor.mark_saved();
        }
    }

    fn open_drafts(&self) -> Vec<OpenDraft> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let Some(rel) = open.editor.rel.clone() else {
            return Vec::new();
        };
        vec![OpenDraft {
            rel: PathBuf::from(rel),
            text: open.editor.text(),
            dirty: open.editor.dirty,
        }]
    }

    fn restore_drag_place(&mut self, place: DragPlace) {
        let Some(open) = &mut self.open else {
            return;
        };
        place.restore(&mut open.tree.expanded, &mut open.tree.scroll);
        let len = open.tree.visible().len();
        if len == 0 {
            open.tree.selected = 0;
        } else if open.tree.selected >= len {
            open.tree.selected = len - 1;
        }
    }

    fn scroll_drag_edge(&mut self, y: f32) {
        let Some(pane) = self.hit.tree_pane else {
            return;
        };
        let top = pane.origin.y / px(1.);
        let bottom = top + pane.size.height / px(1.);
        let delta: i32 = if y < top + 24.0 {
            -1
        } else if y > bottom - 24.0 {
            1
        } else {
            0
        };
        if delta == 0 {
            return;
        }
        let rows = self.tree_rows.max(1);
        let Some(open) = &mut self.open else {
            return;
        };
        let max = open.tree.visible().len().saturating_sub(rows);
        let next = (open.tree.scroll as i32 + delta).clamp(0, max as i32) as usize;
        open.tree.scroll = next;
    }

    fn aim_drop(&mut self, x: f32, y: f32, from: &Path) {
        let pointer = point(px(x), px(y));
        let inside = self
            .hit
            .tree_pane
            .is_some_and(|pane| pane.contains(&pointer));
        if !inside {
            self.drop_rel = None;
            self.clear_hover();
            return;
        }
        let Some((rel, root, kind, expanded)) = self.row_under(x, y) else {
            self.drop_rel = None;
            self.clear_hover();
            return;
        };
        if root {
            self.drop_rel = Some(PathBuf::new());
            self.clear_hover();
        } else if kind == NodeKind::Dir {
            self.drop_rel = Some(rel.clone());
            self.hover_folder(&rel, expanded, from);
        } else {
            self.drop_rel = None;
            self.clear_hover();
        }
    }

    fn row_under(&self, x: f32, y: f32) -> Option<(PathBuf, bool, NodeKind, bool)> {
        let bounds = self.hit.tree?;
        if !bounds.contains(&point(px(x), px(y))) {
            return None;
        }
        let line_h = (self.line_h / px(1.)).max(1.0);
        let row_y = (y - bounds.origin.y / px(1.)) / line_h;
        let index = self.open.as_ref().map(|open| open.tree.scroll).unwrap_or(0)
            + row_y.floor().max(0.0) as usize;
        let rows = self.open.as_ref()?.tree.visible();
        let row = rows.get(index)?;
        Some((row.rel.clone(), row.root, row.kind, row.expanded))
    }

    fn tree_row_at(&self, x: f32, y: f32) -> Option<(usize, PathBuf, bool, NodeKind)> {
        let bounds = self.hit.tree?;
        if !bounds.contains(&point(px(x), px(y))) {
            return None;
        }
        let line_h = (self.line_h / px(1.)).max(1.0);
        let row_y = (y - bounds.origin.y / px(1.)) / line_h;
        let index = self.open.as_ref().map(|open| open.tree.scroll).unwrap_or(0)
            + row_y.floor().max(0.0) as usize;
        let rows = self.open.as_ref()?.tree.visible();
        let row = rows.get(index)?;
        Some((index, row.rel.clone(), row.root, row.kind))
    }

    fn hover_folder(&mut self, rel: &Path, expanded: bool, from: &Path) {
        if expanded {
            self.clear_hover();
            return;
        }
        let ready = self.file_drag.as_ref().is_some_and(|drag| {
            drag.hover_rel.as_deref() == Some(rel)
                && drag
                    .hover_at
                    .is_some_and(|at| hover_ready(at.elapsed().as_millis()))
        });
        if ready {
            if let Some(open) = &mut self.open {
                open.tree.expanded.insert(rel.to_path_buf());
            }
            self.reselect_source(from);
            self.clear_hover();
            return;
        }
        let same = self
            .file_drag
            .as_ref()
            .is_some_and(|drag| drag.hover_rel.as_deref() == Some(rel));
        if !same && let Some(drag) = &mut self.file_drag {
            drag.hover_rel = Some(rel.to_path_buf());
            drag.hover_at = Some(Instant::now());
        }
    }

    fn reselect_source(&mut self, from: &Path) {
        let Some(open) = &mut self.open else {
            return;
        };
        if let Some(index) = open
            .tree
            .visible()
            .iter()
            .position(|row| !row.root && row.rel == from)
        {
            open.tree.selected = index;
        }
    }

    fn clear_hover(&mut self) {
        if let Some(drag) = &mut self.file_drag {
            drag.hover_rel = None;
            drag.hover_at = None;
        }
    }
}
