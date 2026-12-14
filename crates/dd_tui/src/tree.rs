#[allow(unused_imports)] // tests reach these through `crate::tree`.
pub use dd_vault_core::{left_ellipsis, name_column_budget};
pub use dd_vault_core::{middle_ellipsis, tree_title_text, TreeState, VisibleRow};

use std::path::{Path, PathBuf};

use crate::app::{App, ConfirmKind, Modal, NoteSource, PromptKind};
use crate::toasts::ToastLevel;
use dd_vault_core::{
    create_dir, create_file, rename_entry, validate_entry_name, NodeKind as CoreKind,
};

impl App {
    pub fn reload_tree(&mut self) {
        if let Some(vault) = &self.vault {
            self.tree.reload(vault);
            self.preview_epoch = self.preview_epoch.wrapping_add(1);
        }
    }

    pub fn tree_activate(&mut self) {
        if self.tree.filtering || !self.tree.filter.is_empty() {
            if let Some(rel) = self.tree.accept_filter() {
                self.open_file(rel);
            }
            return;
        }
        let Some(row) = self.tree.selected_row() else {
            return;
        };
        if row.root || row.kind == CoreKind::Dir {
            self.tree.toggle_selected();
            return;
        }
        let rel = row.rel.clone();
        self.tree.dismiss_filter();
        self.open_file(rel);
    }

    pub fn begin_new_entry(&mut self) {
        if self.vault.is_none() {
            self.push_toast(ToastLevel::Info, "Open a vault first");
            return;
        }
        let parent = self.tree.parent_rel_for_new();
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::New { parent },
            draft: String::new(),
            cursor: 0,
        });
    }

    pub fn begin_rename(&mut self) {
        let Some(row) = self.tree.selected_row() else {
            return;
        };
        if row.root {
            return;
        }
        let draft = row
            .rel
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cursor = draft.chars().count();
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::Rename {
                rel: row.rel.clone(),
            },
            draft,
            cursor,
        });
    }

    pub fn begin_delete(&mut self) {
        let Some(row) = self.tree.selected_row() else {
            return;
        };
        if row.root {
            return;
        }
        let rel = row.rel.clone();
        let count = self
            .vault
            .as_ref()
            .and_then(|vault| dd_vault_core::count_entry_files(&vault.root, &rel).ok())
            .unwrap_or(0);
        let open = self.editor.rel.as_deref().map(Path::new);
        let unsaved = self.editor.dirty
            && open.is_some_and(|open| open == rel.as_path() || open.starts_with(&rel));
        let mut message = format!("Move {} to trash?\n{count} item(s).", rel.display());
        if unsaved {
            let name = self.editor.rel.as_deref().unwrap_or("this note");
            message.push_str(&format!("\nUnsaved edits in {name} will close."));
        }
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::Delete { rel },
            message,
        });
    }

    pub fn submit_prompt(&mut self) {
        let Some(Modal::Prompt { kind, draft, .. }) = self.modal.clone() else {
            return;
        };
        match kind {
            PromptKind::AiProvider => {
                self.set_ai_provider(&draft);
                return;
            }
            PromptKind::AiKey { then_enable } => {
                self.submit_ai_key(draft, then_enable);
                return;
            }
            PromptKind::AiModel => {
                self.submit_ai_model(draft);
                return;
            }
            PromptKind::VaultPath { create } => {
                self.submit_vault_path(&draft, create);
                return;
            }
            PromptKind::New { .. }
            | PromptKind::Rename { .. }
            | PromptKind::GitCommit { .. }
            | PromptKind::SaveAs
            | PromptKind::NewNote
            | PromptKind::MoveRename { .. } => {}
        }
        let Some(vault) = self.vault.clone() else {
            self.modal = None;
            return;
        };
        match kind {
            PromptKind::New { parent } => match parse_new_name(&draft) {
                Ok((name, is_dir)) => {
                    let rel = if parent.as_os_str().is_empty() {
                        PathBuf::from(&name)
                    } else {
                        parent.join(&name)
                    };
                    let result = if is_dir {
                        create_dir(&vault.root, &rel)
                    } else {
                        create_file(&vault.root, &rel)
                    };
                    match result {
                        Ok(_) => {
                            self.modal = None;
                            self.reload_tree();
                            self.tree.dismiss_filter();
                            if is_dir {
                                self.tree.follow(&rel);
                            } else {
                                self.open_file(rel.clone());
                            }
                            self.refresh_git();
                            self.push_toast(
                                ToastLevel::Success,
                                format!("Created {}", rel.display()),
                            );
                        }
                        Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
                    }
                }
                Err(err) => self.push_toast(ToastLevel::Error, err),
            },
            PromptKind::GitCommit { then_push } => {
                self.submit_git_commit(draft, then_push);
            }
            PromptKind::Rename { rel } => {
                let name = draft.trim();
                if let Err(err) = validate_entry_name(name) {
                    self.push_toast(ToastLevel::Error, err.to_string());
                    return;
                }
                match rename_entry(&vault.root, &rel, name) {
                    Ok(dest) => {
                        let new_rel = dest
                            .strip_prefix(&vault.root)
                            .map(Path::to_path_buf)
                            .unwrap_or_else(|_| PathBuf::from(name));
                        self.remap_open_paths(&rel, &new_rel);
                        self.save_session();
                        self.modal = None;
                        self.reload_tree();
                        self.tree.dismiss_filter();
                        self.tree.follow(&new_rel);
                        self.refresh_git();
                        self.push_toast(
                            ToastLevel::Success,
                            format!("Renamed to {}", new_rel.display()),
                        );
                    }
                    Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
                }
            }
            PromptKind::SaveAs => self.submit_note_name(&draft, NoteSource::Draft),
            PromptKind::NewNote => self.submit_note_name(&draft, NoteSource::New),
            PromptKind::MoveRename { from, dest_dir } => {
                self.submit_move_rename(from, dest_dir, &draft);
            }
            PromptKind::VaultPath { .. }
            | PromptKind::AiProvider
            | PromptKind::AiKey { .. }
            | PromptKind::AiModel => {}
        }
    }

    pub fn confirm_action(&mut self) {
        let Some(Modal::Confirm { kind, .. }) = self.modal.clone() else {
            return;
        };
        if matches!(kind, ConfirmKind::AiSend) {
            self.modal = None;
            self.start_pending_ai();
            return;
        }
        if let ConfirmKind::ForgetVault { name, path } = &kind {
            let name = name.clone();
            let path = path.clone();
            let was_open = self
                .vault
                .as_ref()
                .is_some_and(|vault| vault.root.to_string_lossy() == path);
            if was_open && self.editor.dirty {
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::Leave {
                        next: crate::app::LeaveNext::ForgetVault { name, path },
                    },
                    message: format!(
                        "{} has unsaved changes.",
                        self.editor.rel.as_deref().unwrap_or("This note")
                    ),
                });
                return;
            }
            self.forget_vault(&path, &name);
            return;
        }
        if let ConfirmKind::MakeVault { path, create } = &kind {
            self.confirm_make_vault(path.clone(), *create);
            return;
        }
        let Some(vault) = self.vault.clone() else {
            self.modal = None;
            return;
        };
        match kind {
            ConfirmKind::Delete { rel } => {
                let meta = vault.meta_dir.clone();
                match dd_vault_core::trash_entry(&vault.root, &meta, &rel) {
                    Ok(_) => {
                        if let Some(open) = &self.editor.rel {
                            let open_path = PathBuf::from(open);
                            if open_path == rel || open_path.starts_with(&rel) {
                                self.editor = dd_edit::Editor::empty();
                            }
                        }
                        self.modal = None;
                        self.reload_tree();
                        self.refresh_git();
                        self.push_toast(
                            ToastLevel::Success,
                            format!("Moved {} to trash", rel.display()),
                        );
                    }
                    Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
                }
            }
            ConfirmKind::Discard { next } => {
                self.modal = None;
                match next {
                    crate::app::DiscardNext::Navigate(to) => self.navigate_clean(to),
                }
            }
            ConfirmKind::CreateNote { rel, heading } => {
                self.create_and_open_note(rel, heading);
            }
            ConfirmKind::ReloadDisk { rel } => {
                self.modal = None;
                let opened = dd_vault_core::confined_path(&vault.root, &rel)
                    .ok()
                    .filter(|path| path.is_file());
                let Some(abs) = opened else {
                    self.editor = dd_edit::Editor::empty();
                    self.push_toast(
                        ToastLevel::Warning,
                        format!("{} is gone from disk", rel.display()),
                    );
                    return;
                };
                if self.editor.rel.as_deref() == Some(rel.to_string_lossy().as_ref()) {
                    self.editor.path = Some(abs);
                    match self.editor.reload_from_disk() {
                        Ok(()) => {
                            self.remember_disk(&rel);
                            self.push_toast(ToastLevel::Info, format!("Reloaded {}", rel.display()))
                        }
                        Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
                    }
                } else {
                    self.load_note(rel);
                }
            }
            ConfirmKind::PlaceNote { rel, source } => self.place_note(rel, source),
            ConfirmKind::ForgetVault { .. }
            | ConfirmKind::Leave { .. }
            | ConfirmKind::DiskConflict { .. }
            | ConfirmKind::AiReview
            | ConfirmKind::SaveFailed { .. }
            | ConfirmKind::MakeVault { .. }
            | ConfirmKind::MoveReady { .. }
            | ConfirmKind::MoveReview { .. }
            | ConfirmKind::MoveCollision { .. }
            | ConfirmKind::MoveBlocked { .. } => {}
            ConfirmKind::AiSend => {
                self.modal = None;
                self.start_pending_ai();
            }
        }
    }
}

fn parse_new_name(raw: &str) -> Result<(String, bool), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Name is empty".into());
    }
    let is_dir = trimmed.ends_with('/');
    let name = trimmed.trim_end_matches('/').trim();
    validate_entry_name(name).map_err(|e| e.to_string())?;
    if is_dir {
        Ok((name.to_string(), true))
    } else if name.contains('.') {
        Ok((name.to_string(), false))
    } else {
        Ok((format!("{name}.md"), false))
    }
}
