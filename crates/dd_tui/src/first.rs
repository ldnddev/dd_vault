//! First vault and first note. Nothing is created until a confirm names the path.

use std::path::{Path, PathBuf};

use crate::app::{leave_message, App, ConfirmKind, Modal, NoteSource, PromptKind};
use crate::toasts::ToastLevel;
use dd_vault_core::{
    daily_rel, ensure_daily, init, notes_file_rel, open, today_ymd, write_vault_file, Vault,
    VaultConfig,
};

impl App {
    pub fn picker_len(&self) -> usize {
        let n = self.registry.vaults.len();
        if n == 0 {
            2
        } else {
            n
        }
    }

    pub fn begin_vault_path(&mut self, create: bool) {
        self.leader = crate::app::Leader::None;
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::VaultPath { create },
            draft: String::new(),
            cursor: 0,
        });
    }

    /// A clean empty editor with a vault open, still in normal mode.
    pub fn editor_is_blank(&self) -> bool {
        self.vault.is_some()
            && self.editor.rel.is_none()
            && !self.editor.dirty
            && self.editor.text().is_empty()
            && matches!(self.editor.mode, dd_edit::Mode::Normal)
    }

    /// The tree column is hidden while the editor or preview is the focused pane.
    pub fn needs_tree_hint(&self) -> bool {
        self.vault.is_some()
            && !self.focus
            && !self.zen
            && !self.preview_read
            && !self.tree_layout_visible()
            && matches!(
                self.pane,
                crate::app::Pane::Editor | crate::app::Pane::Preview
            )
    }

    pub fn begin_new_note(&mut self) {
        if self.vault.is_none() {
            self.push_toast(ToastLevel::Info, "Open a vault first");
            return;
        }
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::NewNote,
            draft: String::new(),
            cursor: 0,
        });
    }

    pub fn begin_save_draft(&mut self) {
        if self.vault.is_none() {
            self.push_toast(ToastLevel::Error, "No vault open");
            return;
        }
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::SaveAs,
            draft: String::new(),
            cursor: 0,
        });
    }

    /// Open today's note, or ask before creating it.
    pub fn offer_daily(&mut self) {
        let Some(vault) = self.vault.clone() else {
            self.push_toast(ToastLevel::Error, "No vault open");
            return;
        };
        let cfg = VaultConfig::load_for(&vault, self.paths.as_ref());
        let rel = daily_rel(&cfg.daily_note_path, &today_ymd());
        let exists = dd_vault_core::confined_path(&vault.root, &rel)
            .ok()
            .is_some_and(|path| path.is_file());
        if exists {
            self.open_file(rel);
            return;
        }
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::PlaceNote {
                rel: rel.clone(),
                source: NoteSource::Daily,
            },
            message: format!("Create {}?", rel.display()),
        });
    }

    pub fn submit_vault_path(&mut self, draft: &str, create: bool) {
        if draft.trim().is_empty() {
            self.push_toast(ToastLevel::Error, "Path is empty");
            return;
        }
        let path = expand_vault_path(draft);
        let message = if create {
            format!("Create a vault at {}?", path.display())
        } else {
            format!("Open the vault at {}?", path.display())
        };
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::MakeVault { path, create },
            message,
        });
    }

    pub fn submit_note_name(&mut self, draft: &str, source: NoteSource) {
        match notes_file_rel(draft) {
            Ok(rel) => {
                let verb = match source {
                    NoteSource::Draft => "Save as",
                    NoteSource::New | NoteSource::Daily => "Create",
                };
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::PlaceNote {
                        rel: rel.clone(),
                        source,
                    },
                    message: format!("{verb} {}?", rel.display()),
                });
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    pub fn confirm_make_vault(&mut self, path: PathBuf, create: bool) {
        let result = if create { init(&path) } else { open(&path) };
        match result {
            Ok(vault) => self.set_open_vault(vault),
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    pub fn place_note(&mut self, rel: PathBuf, source: NoteSource) {
        let Some(vault) = self.vault.clone() else {
            self.push_toast(ToastLevel::Error, "No vault open");
            return;
        };
        if !matches!(source, NoteSource::Daily) {
            let exists = dd_vault_core::confined_path(&vault.root, &rel)
                .ok()
                .is_some_and(|path| path.exists());
            if exists {
                self.push_toast(
                    ToastLevel::Error,
                    format!("{} already exists", rel.display()),
                );
                return;
            }
        }
        match source {
            NoteSource::Draft => self.write_draft_as(&vault.root, &rel),
            NoteSource::New => self.write_new_note(&vault.root, &rel),
            NoteSource::Daily => self.write_daily(&vault),
        }
    }

    pub fn cancel_pending_place(&mut self) {
        if let Some(next) = self.pending_leave.take() {
            self.modal = Some(Modal::Confirm {
                kind: ConfirmKind::Leave { next },
                message: leave_message(&self.editor),
            });
        } else {
            self.modal = None;
        }
    }

    fn write_draft_as(&mut self, root: &Path, rel: &Path) {
        let text = self.editor.text();
        match write_vault_file(root, rel, text.as_bytes()) {
            Ok(path) => {
                self.editor.path = Some(path);
                self.editor.rel = Some(rel.to_string_lossy().into_owned());
                self.editor.mark_saved();
                self.remember_disk(rel);
                self.modal = None;
                self.reload_tree();
                self.refresh_git();
                self.save_session();
                self.push_toast(ToastLevel::Success, format!("Saved {}", rel.display()));
                if let Some(next) = self.pending_leave.take() {
                    self.finish_leave(next);
                }
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    fn write_new_note(&mut self, root: &Path, rel: &Path) {
        let stem = rel
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());
        let body = format!("# {stem}\n\n");
        match write_vault_file(root, rel, body.as_bytes()) {
            Ok(_) => {
                self.modal = None;
                self.reload_tree();
                self.refresh_git();
                self.load_note(rel.to_path_buf());
                self.save_session();
                self.push_toast(ToastLevel::Success, format!("Created {}", rel.display()));
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    fn write_daily(&mut self, vault: &Vault) {
        let cfg = VaultConfig::load_for(vault, self.paths.as_ref());
        match ensure_daily(&vault.root, &cfg.daily_note_path, &today_ymd()) {
            Ok(rel) => {
                self.modal = None;
                self.reload_tree();
                self.refresh_git();
                self.open_file(rel);
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }
}

fn expand_vault_path(raw: &str) -> PathBuf {
    let path = PathBuf::from(raw.trim());
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}
