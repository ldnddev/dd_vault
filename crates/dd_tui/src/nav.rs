//! Wikilink follow, jump list, and session restore.

use std::path::{Path, PathBuf};

use dd_vault_core::{
    external_open_target, is_external_url, link_at, wikilink_new_rel, Jump, ResolvedLink, Session,
};

use crate::open_ext;

use crate::app::{App, ConfirmKind, DiscardNext, FinderKind, JumpAction, Modal, NavigateTo, Pane};
use crate::toasts::ToastLevel;

impl App {
    pub fn current_jump(&self) -> Option<Jump> {
        Some(Jump {
            rel: PathBuf::from(self.editor.rel.as_ref()?),
            cursor: self.editor.cursor(),
            scroll: self.editor.scroll,
            scroll_off: self.editor.scroll_off,
        })
    }

    pub fn navigate(&mut self, to: NavigateTo) {
        if self.editor.rel.as_deref() == Some(to.rel.to_string_lossy().as_ref()) {
            self.commit_jump(&to, self.current_jump());
            self.apply_navigate_view(&to);
            self.tree.reveal(&to.rel);
            self.save_session();
            return;
        }
        if self.editor.dirty {
            self.modal = Some(Modal::Confirm {
                kind: ConfirmKind::Discard {
                    next: DiscardNext::Navigate(to.clone()),
                },
                message: format!("Discard unsaved changes and open {}?", to.rel.display()),
            });
            return;
        }
        self.navigate_clean(to);
    }

    pub(crate) fn navigate_clean(&mut self, to: NavigateTo) {
        let here = self.current_jump();
        self.load_note(to.rel.clone());
        if self.editor.rel.as_deref() != Some(to.rel.to_string_lossy().as_ref()) {
            return;
        }
        self.commit_jump(&to, here);
        self.apply_navigate_view(&to);
        self.tree.reveal(&to.rel);
        self.save_session();
    }

    fn commit_jump(&mut self, to: &NavigateTo, here: Option<Jump>) {
        match to.jump {
            JumpAction::Record => {
                if let Some(here) = here {
                    self.jumps.push(here);
                }
            }
            JumpAction::Back => {
                let here = here.unwrap_or_else(|| Jump {
                    rel: to.rel.clone(),
                    cursor: to.cursor.unwrap_or(0),
                    scroll: to.scroll.unwrap_or(0),
                    scroll_off: to.scroll_off.unwrap_or(0),
                });
                let _ = self.jumps.back(here);
            }
            JumpAction::Forward => {
                let here = here.unwrap_or_else(|| Jump {
                    rel: to.rel.clone(),
                    cursor: to.cursor.unwrap_or(0),
                    scroll: to.scroll.unwrap_or(0),
                    scroll_off: to.scroll_off.unwrap_or(0),
                });
                let _ = self.jumps.forward(here);
            }
        }
    }

    fn apply_navigate_view(&mut self, to: &NavigateTo) {
        if let Some(cursor) = to.cursor {
            self.editor
                .restore_view(cursor, to.scroll.unwrap_or(0), to.scroll_off.unwrap_or(0));
        } else if let Some(heading) = &to.heading {
            jump_to_heading(&mut self.editor, heading);
        }
        self.pane = Pane::Editor;
        if (1..80).contains(&self.body_width) {
            self.explore = false;
        }
    }

    pub fn follow_link(&mut self, from_gf: bool) {
        let Some(src) = self.editor.rel.as_ref().map(|_| self.editor.text()) else {
            if from_gf {
                self.push_toast(ToastLevel::Info, "Open a note first");
            }
            return;
        };
        let Some(link) = link_at(&src, self.editor.cursor()) else {
            if from_gf {
                self.push_toast(ToastLevel::Info, "No link under the caret");
            }
            return;
        };
        self.follow_target(&link.dst_raw, link.dst_heading.as_deref());
    }

    pub fn follow_target(&mut self, raw: &str, heading: Option<&str>) {
        let dst = raw
            .split('#')
            .next()
            .unwrap_or(raw)
            .split('|')
            .next()
            .unwrap_or(raw)
            .trim();
        if dst.is_empty() {
            return;
        }
        if is_external_url(dst) {
            self.push_toast(
                ToastLevel::Info,
                "External link. gx, Ctrl+Enter, or Ctrl+click opens it",
            );
            return;
        }
        if dd_render::looks_like_image(dst) {
            self.push_toast(ToastLevel::Info, "Image links stay in the preview");
            return;
        }
        if self.open_resolved(dst, heading) {
            return;
        }
        let path_like = dst.contains('/') || dst.contains('\\');
        if !path_like {
            if let Some(rel) = self.tree.find_file(dst) {
                self.navigate(NavigateTo {
                    rel,
                    heading: heading.map(str::to_string),
                    cursor: None,
                    scroll: None,
                    scroll_off: None,
                    jump: JumpAction::Record,
                });
                return;
            }
        }
        let current = self.editor.rel.as_ref().map(PathBuf::from);
        match wikilink_new_rel(current.as_deref(), dst) {
            Ok(rel) => {
                self.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::CreateNote {
                        rel: rel.clone(),
                        heading: heading.map(str::to_string),
                    },
                    message: format!("Create {} and open it?", rel.display()),
                });
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    /// One note for an external open. Ambiguous names stay unresolved.
    fn resolved_note_path(&self, dst: &str) -> Option<PathBuf> {
        let from = self.editor.rel.as_ref().map(PathBuf::from);
        if let Some(idx) = &self.index {
            match idx.resolve_link(dst, from.as_deref()) {
                Ok(ResolvedLink::Exact(path)) => return Some(PathBuf::from(path)),
                Ok(ResolvedLink::Ambiguous(_)) | Err(_) => return None,
                Ok(ResolvedLink::Missing) => {}
            }
        }
        if dst.contains('/') || dst.contains('\\') {
            None
        } else {
            self.tree.find_file(dst)
        }
    }

    /// `true` when the index opened a note, opened a chooser, or reported an error.
    fn open_resolved(&mut self, dst: &str, heading: Option<&str>) -> bool {
        let from = self.editor.rel.as_ref().map(PathBuf::from);
        let resolved = match &self.index {
            Some(idx) => idx.resolve_link(dst, from.as_deref()),
            None => return false,
        };
        match resolved {
            Ok(ResolvedLink::Exact(path)) => {
                self.navigate(NavigateTo {
                    rel: PathBuf::from(path),
                    heading: heading.map(str::to_string),
                    cursor: None,
                    scroll: None,
                    scroll_off: None,
                    jump: JumpAction::Record,
                });
                true
            }
            Ok(ResolvedLink::Ambiguous(hits)) => {
                self.modal = Some(Modal::Finder {
                    kind: FinderKind::Files,
                    query: dst.to_string(),
                    cursor: dst.chars().count(),
                    selected: 0,
                    hits,
                });
                true
            }
            Ok(ResolvedLink::Missing) => false,
            Err(err) => {
                self.push_toast(ToastLevel::Error, err.to_string());
                true
            }
        }
    }

    pub fn create_and_open_note(&mut self, rel: PathBuf, heading: Option<String>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.modal = None;
        let existing = match dd_vault_core::confined_path(&vault.root, &rel) {
            Ok(path) => path.is_file(),
            Err(err) => {
                self.push_toast(ToastLevel::Error, err.to_string());
                return;
            }
        };
        if !existing {
            let title = rel
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled");
            let body = format!("# {title}\n");
            if let Err(err) = dd_vault_core::write_vault_file(&vault.root, &rel, body.as_bytes()) {
                self.push_toast(ToastLevel::Error, err.to_string());
                return;
            }
            self.reload_tree();
            self.refresh_git();
            self.queue_reindex();
        }
        self.navigate(NavigateTo {
            rel,
            heading,
            cursor: None,
            scroll: None,
            scroll_off: None,
            jump: JumpAction::Record,
        });
    }

    pub fn jump_back(&mut self) {
        let Some(dest) = self.jumps.peek_back().cloned() else {
            self.push_toast(ToastLevel::Info, "Jump list is empty");
            return;
        };
        self.navigate(NavigateTo::from_jump(dest, JumpAction::Back));
    }

    pub fn jump_forward(&mut self) {
        let Some(dest) = self.jumps.peek_forward().cloned() else {
            self.push_toast(ToastLevel::Info, "Jump list is empty");
            return;
        };
        self.navigate(NavigateTo::from_jump(dest, JumpAction::Forward));
    }

    pub fn preview_follow_at(&mut self, x: u16, y: u16) -> bool {
        let inner = self.preview_inner;
        if x < inner.x || y < inner.y || x >= inner.x + inner.width || y >= inner.y + inner.height {
            return false;
        }
        let Some(cache) = &self.preview_cache else {
            return false;
        };
        let width = inner.width.max(1) as usize;
        let visual = (y - inner.y) as usize + self.preview_scroll as usize;
        let col = (x - inner.x) as usize;
        let Some((line, col0)) = visual_preview_line(&cache.text, width, visual) else {
            return false;
        };
        let Some(link) = link_at(&line, col0.saturating_add(col)) else {
            return false;
        };
        self.follow_target(&link.dst_raw, link.dst_heading.as_deref());
        true
    }

    /// `gx`, Ctrl+Enter, or Ctrl+click: open the link in the default app.
    pub fn open_external_at_caret(&mut self) {
        let Some(src) = self.editor.rel.as_ref().map(|_| self.editor.text()) else {
            self.push_toast(ToastLevel::Info, "Open a note first");
            return;
        };
        let Some(link) = link_at(&src, self.editor.cursor()) else {
            self.push_toast(ToastLevel::Info, "No link under the caret");
            return;
        };
        self.open_external_raw(&link.dst_raw);
    }

    pub fn open_external_at_preview(&mut self, x: u16, y: u16) {
        let Some(target) = self.preview_target_at(x, y) else {
            self.push_toast(ToastLevel::Info, "No link under the pointer");
            return;
        };
        self.open_external_raw(&target);
    }

    pub fn open_external_on_preview_row(&mut self) {
        let row = if self.preview_read {
            self.preview_row
        } else {
            self.preview_scroll as usize
        };
        let Some(target) = self.preview_target_on_row(row) else {
            self.push_toast(ToastLevel::Info, "No link on this preview line");
            return;
        };
        self.open_external_raw(&target);
    }

    fn open_external_raw(&mut self, raw: &str) {
        match self.external_target(raw) {
            Ok(target) => match open_ext::launch_default_app(&target) {
                Ok(()) => self.push_toast(ToastLevel::Info, "Opened in the default app"),
                Err(err) => self.push_toast(ToastLevel::Error, err),
            },
            Err(err) => self.push_toast(ToastLevel::Info, err),
        }
    }

    fn external_target(&self, raw: &str) -> Result<String, String> {
        let dst = raw
            .split('#')
            .next()
            .unwrap_or(raw)
            .split('|')
            .next()
            .unwrap_or(raw)
            .trim();
        let resolved = if dst.is_empty() || is_external_url(dst) {
            None
        } else {
            self.resolved_note_path(dst)
        };
        external_open_target(
            self.vault.as_ref().map(|vault| vault.root.as_path()),
            resolved.as_deref(),
            raw,
        )
    }

    fn preview_target_at(&self, x: u16, y: u16) -> Option<String> {
        let inner = self.preview_inner;
        if x < inner.x || y < inner.y || x >= inner.x + inner.width || y >= inner.y + inner.height {
            return None;
        }
        let visual = (y - inner.y) as usize + self.preview_scroll as usize;
        let local = (x - inner.x) as usize;
        if self.preview_read {
            let (line, col0) = self.preview_origin.get(visual).copied()?;
            return self.link_covering(line, col0 + local, 1);
        }
        let cache = self.preview_cache.as_ref()?;
        let width = inner.width.max(1) as usize;
        let (line, col) = rendered_pos(&cache.text, width, visual, local)?;
        self.link_covering(line, col, 1)
    }

    fn preview_target_on_row(&self, visual_row: usize) -> Option<String> {
        if self.preview_read {
            let (line, col0) = self.preview_origin.get(visual_row).copied()?;
            let span = self
                .preview_lines
                .get(visual_row)
                .map(|line| line.chars().count())
                .unwrap_or(1)
                .max(1);
            return self.link_covering(line, col0, span);
        }
        let cache = self.preview_cache.as_ref()?;
        let width = self.preview_inner.width.max(1) as usize;
        let (line, col) = rendered_pos(&cache.text, width, visual_row, 0)?;
        self.link_covering(line, col, width)
    }

    fn link_covering(&self, line: usize, col: usize, span: usize) -> Option<String> {
        let cache = self.preview_cache.as_ref()?;
        let end = col.saturating_add(span.max(1));
        if let Some(hit) = cache
            .links
            .iter()
            .find(|link| link.line == line && link.start < end && link.end > col)
        {
            return Some(hit.target.clone());
        }
        let rendered = cache.text.lines.get(line)?;
        let plain: String = rendered
            .spans
            .iter()
            .map(|sp| sp.content.as_ref())
            .collect();
        let chars = plain.chars().count();
        let mut i = col.min(chars);
        let stop = end.min(chars);
        while i < stop {
            if let Some(link) = link_at(&plain, i) {
                return Some(link.dst_raw);
            }
            i += 1;
        }
        None
    }

    pub fn save_session(&mut self) {
        let Some(vault) = &self.vault else {
            return;
        };
        let pane = match self.pane {
            Pane::Tree => "tree",
            Pane::Editor => "editor",
            Pane::Preview => "preview",
        };
        let session = Session {
            note: self.editor.rel.clone(),
            cursor: self.editor.cursor(),
            scroll: self.editor.scroll,
            scroll_off: self.editor.scroll_off,
            wrap: Some(self.wrap_notes),
            preview: Some(self.preview_visible),
            preview_scroll: self.preview_scroll,
            preview_split: self.preview_split,
            tree_split: self.tree_split,
            widen_tree: self.widen_tree,
            zen: self.zen,
            focus: self.focus,
            explore: self.explore,
            pane: Some(pane.into()),
            tree_expanded: self.tree.expanded_list(),
            tree_selected: self
                .tree
                .selected_rel()
                .map(|path| path.display().to_string()),
            tree_top: self.tree.top_rel().map(|path| path.display().to_string()),
            tree_place: true,
        };
        let _ = session.save(&vault.meta_dir);
    }

    pub fn restore_session(&mut self) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let Some(session) = Session::load(&vault.meta_dir) else {
            return;
        };
        if let Some(w) = session.wrap {
            self.wrap_notes = w;
        }
        if let Some(p) = session.preview {
            self.preview_visible = p;
        }
        self.preview_scroll = session.preview_scroll;
        self.preview_split = session.preview_split;
        self.tree_split = session.tree_split;
        self.widen_tree = session.widen_tree;
        self.tree_hold = false;
        self.zen = session.zen;
        self.focus = session.focus;
        self.explore = session.explore;
        if session.tree_place {
            self.tree.restore_place(
                &session.tree_expanded,
                session.tree_selected.as_deref(),
                session.tree_top.as_deref(),
            );
        }
        if let Some(rel) = session.note {
            let rel_path = PathBuf::from(&rel);
            let inside = dd_vault_core::confined_path(&vault.root, &rel_path)
                .ok()
                .is_some_and(|path| path.is_file());
            if inside {
                self.load_note(rel_path);
                self.editor
                    .restore_view(session.cursor, session.scroll, session.scroll_off);
                if session.tree_place {
                    self.tree.mark_open(Path::new(&rel));
                } else {
                    self.tree.reveal(Path::new(&rel));
                }
            }
        }
        self.pane = match session.pane.as_deref() {
            Some("tree") if self.tree_layout_visible() => Pane::Tree,
            Some("preview") if self.preview_layout_visible() => Pane::Preview,
            _ => {
                if self.editor.rel.is_some() {
                    Pane::Editor
                } else {
                    Pane::Tree
                }
            }
        };
        if self.zen {
            self.pane = Pane::Editor;
        }
    }
}

fn jump_to_heading(editor: &mut dd_edit::Editor, heading: &str) {
    let want = heading.trim();
    for (i, line) in editor.text().lines().enumerate() {
        let t = line.trim();
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let text = t[hashes..].trim();
            if text.eq_ignore_ascii_case(want) {
                editor.go_line(i + 1);
                return;
            }
        }
    }
}

fn rendered_pos(
    text: &ratatui::text::Text<'_>,
    width: usize,
    visual_row: usize,
    local_col: usize,
) -> Option<(usize, usize)> {
    let w = width.max(1);
    let mut vis = 0usize;
    for (i, line) in text.lines.iter().enumerate() {
        let s: String = line.spans.iter().map(|sp| sp.content.as_ref()).collect();
        let n = s.chars().count();
        let rows = n.div_ceil(w).max(1);
        if visual_row < vis + rows {
            let row_in = visual_row - vis;
            return Some((i, row_in * w + local_col));
        }
        vis += rows;
    }
    None
}

fn visual_preview_line(
    text: &ratatui::text::Text<'_>,
    width: usize,
    visual_row: usize,
) -> Option<(String, usize)> {
    let w = width.max(1);
    let mut vis = 0usize;
    for line in &text.lines {
        let s: String = line.spans.iter().map(|sp| sp.content.as_ref()).collect();
        let n = s.chars().count();
        let rows = n.div_ceil(w).max(1);
        if visual_row < vis + rows {
            let row_in = visual_row - vis;
            return Some((s, row_in * w));
        }
        vis += rows;
    }
    None
}
