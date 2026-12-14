//! Move one file inside the vault and keep the links that name it.

use std::path::{Path, PathBuf};

use dd_vault_core::{
    apply_move, filter_folders, plan_move, undo_move, vault_folders, MoveError, MovePlan, NodeKind,
    OpenDraft,
};

use crate::app::{App, ConfirmKind, Modal, Pane, PromptKind};
use crate::toasts::ToastLevel;

impl App {
    pub(crate) fn begin_move(&mut self) {
        let Some(row) = self.tree.selected_row() else {
            self.push_toast(ToastLevel::Warning, "Select a file to move");
            return;
        };
        if row.root || row.kind == NodeKind::Dir {
            self.push_toast(ToastLevel::Warning, "Move one file at a time");
            return;
        }
        self.open_move_picker(row.rel);
    }

    pub(crate) fn accept_move_dest(&mut self) {
        let Some((from, dest)) = (match &self.modal {
            Some(Modal::MoveTo {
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
            self.push_toast(ToastLevel::Warning, "Choose a folder");
            return;
        };
        self.preview_move(from, dest, None);
    }

    pub(crate) fn move_picker(&mut self, delta: i32) {
        let (len, selected) = match &self.modal {
            Some(Modal::MoveTo {
                query,
                folders,
                selected,
                ..
            }) => (filter_folders(folders, query).len(), *selected),
            _ => return,
        };
        if len == 0 {
            return;
        }
        let next = (selected as i32 + delta).clamp(0, len as i32 - 1) as usize;
        if let Some(Modal::MoveTo { selected, .. }) = &mut self.modal {
            *selected = next;
        }
    }

    pub(crate) fn apply_planned_move(&mut self) {
        let Some(plan) = (match &self.modal {
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveReady { plan } | ConfirmKind::MoveReview { plan },
                ..
            }) => Some(plan.clone()),
            _ => None,
        }) else {
            return;
        };
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            self.modal = None;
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
                self.modal = None;
                self.push_toast(ToastLevel::Info, "Already in this folder");
            }
            Err(err) => {
                self.modal = None;
                self.push_toast(ToastLevel::Error, err.to_string());
            }
        }
    }

    pub(crate) fn show_move_review(&mut self) {
        let Some(plan) = self.ready_plan() else {
            return;
        };
        let message = format!("{}\n\n{}", plan.summary(), plan.review_text());
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::MoveReview { plan },
            message,
        });
    }

    pub(crate) fn show_move_summary(&mut self) {
        let Some(plan) = self.ready_plan() else {
            return;
        };
        let message = plan.summary();
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::MoveReady { plan },
            message,
        });
    }

    pub(crate) fn begin_move_rename(&mut self) {
        let Some((from, dest_dir)) = (match &self.modal {
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveCollision { from, dest_dir, .. },
                ..
            }) => Some((from.clone(), dest_dir.clone())),
            _ => None,
        }) else {
            return;
        };
        let draft = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cursor = draft.chars().count();
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::MoveRename { from, dest_dir },
            draft,
            cursor,
        });
    }

    pub(crate) fn reopen_move_picker(&mut self) {
        let Some(from) = (match &self.modal {
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveCollision { from, .. },
                ..
            }) => Some(from.clone()),
            _ => None,
        }) else {
            return;
        };
        self.open_move_picker(from);
    }

    pub(crate) fn retry_blocked_move(&mut self) {
        let Some(plan) = (match &self.modal {
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveBlocked { plan },
                ..
            }) => Some(plan.clone()),
            _ => None,
        }) else {
            return;
        };
        self.preview_move(plan.from, plan.dest_dir, Some(plan.file_name));
    }

    pub(crate) fn submit_move_rename(&mut self, from: PathBuf, dest_dir: PathBuf, draft: &str) {
        let trimmed = draft.trim();
        if trimmed.is_empty() || trimmed.ends_with('/') {
            self.push_toast(ToastLevel::Warning, "Move one file at a time");
            return;
        }
        let name = if trimmed.contains('.') {
            trimmed.to_string()
        } else {
            format!("{trimmed}.md")
        };
        if let Err(err) = dd_vault_core::validate_entry_name(&name) {
            self.push_toast(ToastLevel::Error, err.to_string());
            return;
        }
        self.preview_move(from, dest_dir, Some(name));
    }

    pub(crate) fn undo_last_move(&mut self) {
        let Some(undo) = self.undo_move.clone() else {
            self.push_toast(ToastLevel::Info, "Nothing to undo");
            return;
        };
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            return;
        };
        let drafts = self.open_drafts();
        match undo_move(&root, &undo, &drafts) {
            Ok(updates) => {
                let open_before = self.editor.rel.clone();
                let was_dirty = self.editor.dirty;
                self.remap_open_paths(&undo.to, &undo.from);
                self.apply_draft_update(&open_before, was_dirty, &updates);
                if let Some(rel) = self.editor.rel.clone() {
                    self.remember_disk(Path::new(&rel));
                }
                self.undo_move = None;
                self.modal = None;
                self.reload_tree();
                self.tree.follow(&undo.from);
                self.pane = Pane::Tree;
                self.preview_cache = None;
                self.refresh_git();
                self.queue_reindex();
                self.save_session();
                let name = undo
                    .from
                    .file_name()
                    .map(|part| part.to_string_lossy().into_owned())
                    .unwrap_or_else(|| undo.from.display().to_string());
                self.push_toast(ToastLevel::Success, format!("Undid the move of {name}"));
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    fn open_move_picker(&mut self, from: PathBuf) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            self.push_toast(ToastLevel::Warning, "Open a vault first");
            return;
        };
        match vault_folders(&root) {
            Ok(folders) => {
                self.modal = Some(Modal::MoveTo {
                    from,
                    query: String::new(),
                    cursor: 0,
                    selected: 0,
                    folders,
                });
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    fn preview_move(&mut self, from: PathBuf, dest_dir: PathBuf, new_name: Option<String>) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            self.modal = None;
            return;
        };
        match plan_move(&root, &from, &dest_dir, new_name.as_deref()) {
            Ok(plan) if plan.blocked() => self.show_blocked(plan),
            Ok(plan) if plan.notes.is_empty() => {
                let message = plan.summary();
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::MoveReady { plan },
                    message,
                });
                self.apply_planned_move();
            }
            Ok(plan) => {
                let message = plan.summary();
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::MoveReady { plan },
                    message,
                });
            }
            Err(MoveError::SamePlace) => {
                self.modal = None;
                self.push_toast(ToastLevel::Info, "Already in this folder");
            }
            Err(MoveError::Collision { dest }) => self.show_collision(from, dest_dir, dest),
            Err(err) => {
                self.modal = None;
                self.push_toast(ToastLevel::Error, err.to_string());
            }
        }
    }

    fn rebuild_move_preview(&mut self, plan: &MovePlan, root: &Path, rel: &Path) {
        let prefix = format!("{} changed. The preview was rebuilt.", rel.display());
        match plan_move(root, &plan.from, &plan.dest_dir, Some(&plan.file_name)) {
            Ok(next) if next.blocked() => self.show_blocked(next),
            Ok(next) => {
                let message = format!("{prefix}\n{}", next.summary());
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::MoveReady { plan: next },
                    message,
                });
            }
            Err(MoveError::Collision { dest }) => {
                self.show_collision(plan.from.clone(), plan.dest_dir.clone(), dest);
            }
            Err(MoveError::SamePlace) => {
                self.modal = None;
                self.push_toast(ToastLevel::Info, "Already in this folder");
            }
            Err(err) => {
                self.modal = None;
                self.push_toast(ToastLevel::Error, err.to_string());
            }
        }
    }

    fn show_blocked(&mut self, plan: MovePlan) {
        let message = plan.blocked_text();
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::MoveBlocked { plan },
            message,
        });
    }

    fn show_collision(&mut self, from: PathBuf, dest_dir: PathBuf, dest: PathBuf) {
        let message = format!(
            "{} already exists.\nRename and move, choose another folder, or cancel.",
            dest.display()
        );
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::MoveCollision { from, dest_dir },
            message,
        });
    }

    fn ready_plan(&self) -> Option<MovePlan> {
        match &self.modal {
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveReady { plan } | ConfirmKind::MoveReview { plan },
                ..
            }) => Some(plan.clone()),
            _ => None,
        }
    }

    fn finish_applied(&mut self, plan: &MovePlan, applied: dd_vault_core::AppliedMove) {
        let open_before = self.editor.rel.clone();
        let was_dirty = self.editor.dirty;
        self.remap_open_paths(&plan.from, &plan.to);
        self.apply_draft_update(&open_before, was_dirty, &applied.drafts);
        if let Some(rel) = self.editor.rel.clone() {
            self.remember_disk(Path::new(&rel));
        }
        self.undo_move = Some(applied.undo);
        self.modal = None;
        self.reload_tree();
        self.tree.follow(&plan.to);
        self.pane = Pane::Tree;
        self.preview_cache = None;
        self.refresh_git();
        self.queue_reindex();
        self.save_session();
        self.push_toast(ToastLevel::Success, format!("{} · Undo move", plan.toast()));
    }

    fn apply_draft_update(
        &mut self,
        open_before: &Option<String>,
        was_dirty: bool,
        updates: &[dd_vault_core::DraftUpdate],
    ) {
        let Some(update) = updates.iter().find(|item| {
            open_before
                .as_deref()
                .is_some_and(|rel| Path::new(rel) == item.path_before)
        }) else {
            return;
        };
        self.editor.splice_document(&update.text);
        if update.wrote_disk && !was_dirty {
            self.editor.mark_saved();
        }
    }

    fn open_drafts(&self) -> Vec<OpenDraft> {
        let Some(rel) = self.editor.rel.clone() else {
            return Vec::new();
        };
        vec![OpenDraft {
            rel: PathBuf::from(rel),
            text: self.editor.text(),
            dirty: self.editor.dirty,
        }]
    }
}
