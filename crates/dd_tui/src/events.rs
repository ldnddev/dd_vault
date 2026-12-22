use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use dd_edit::{
    line_backspace, line_click, line_delete, line_end, line_home, line_insert, line_insert_str,
    line_left, line_right, sanitize_hex_paste, sanitize_paste, Key as EditKey, Mode,
};

use crate::app::{
    App, ConfirmKind, FinderKind, Leader, Modal, MouseDrag, Pane, PromptKind, SplitDrag,
    DOUBLE_CLICK_MS,
};
use crate::theme::{apply_palette, extra_theme_fields, THEME_FILENAME};
use crate::toasts::ToastLevel;

pub fn handle_event(app: &mut App, evt: Event) -> Result<bool> {
    match &evt {
        Event::FocusGained => return Ok(app.refresh_followed_theme()),
        Event::FocusLost => return Ok(false),
        Event::Key(k) if k.kind == KeyEventKind::Release => return Ok(false),
        Event::Mouse(m) if matches!(m.kind, MouseEventKind::Moved) => return Ok(false),
        Event::Resize(_, _) => return Ok(true),
        _ => {}
    }
    // Live theme edits can change colors without moving selection.
    let force_theme = app.show_theme && matches!(evt, Event::Key(_));
    let before = ViewTick::capture(app);
    dispatch_event(app, evt)?;
    if force_theme {
        return Ok(true);
    }
    Ok(ViewTick::capture(app) != before)
}

/// Visible TUI state. Equal ticks mean the event did not need a redraw.
#[derive(Clone, PartialEq, Eq)]
struct ViewTick {
    pane: Pane,
    show_help: bool,
    help_scroll: u16,
    settings_nav: u8,
    settings_row: usize,
    show_theme: bool,
    theme_sel: usize,
    hex_cursor: usize,
    hex_edit: bool,
    has_modal: bool,
    modal_sel: usize,
    modal_q: usize,
    modal_n: usize,
    modal_cursor: usize,
    prompt_kind: u8,
    editor_mode: Mode,
    editor_cursor: usize,
    editor_dirty: bool,
    editor_scroll: usize,
    editor_off: usize,
    editor_cmd: usize,
    cmd_cursor: usize,
    editor_rel: Option<String>,
    editor_lines: usize,
    editor_chars: usize,
    editor_visual_line: bool,
    tree_sel: usize,
    tree_scroll: usize,
    tree_filter: usize,
    filter_cursor: usize,
    tree_filtering: bool,
    tree_shape: String,
    preview_scroll: u16,
    preview_visible: bool,
    preview_read: bool,
    preview_row: usize,
    preview_visual: Option<usize>,
    wrap_notes: bool,
    zen: bool,
    focus: bool,
    explore: bool,
    tree_split: u16,
    preview_split: u16,
    widen_tree: bool,
    tree_hold: bool,
    toasts: usize,
    leader: Leader,
    git_state: dd_vault_core::GitState,
    ai_size: crate::ai::AiSize,
    ai_draft: usize,
    ai_cursor: usize,
    ai_stream: usize,
    ai_scroll: u16,
    ai_transcript: usize,
    busy: bool,
    should_quit: bool,
}

impl ViewTick {
    fn capture(app: &App) -> Self {
        let (modal_sel, modal_q, modal_n, prompt_kind) = match &app.modal {
            Some(Modal::Finder {
                selected,
                query,
                hits,
                ..
            }) => (*selected, query.len(), hits.len(), 1),
            Some(Modal::Palette {
                selected,
                query,
                items,
                ..
            }) => (*selected, query.len(), items.len(), 2),
            Some(Modal::VaultPicker { selected }) => (*selected, 0, 0, 3),
            Some(Modal::Prompt { draft, .. }) => (0, draft.len(), 0, 4),
            Some(Modal::Confirm { kind, message }) => (confirm_tag(kind), message.len(), 0, 5),
            Some(Modal::Notice { message, .. }) => (0, message.len(), 0, 6),
            Some(Modal::MoveTo {
                selected, query, ..
            }) => (*selected, query.len(), 0, 7),
            Some(Modal::LocalGraph {
                selected, graph, ..
            }) => (*selected, graph.center_path.len(), graph.linked_count(), 8),
            None => (0, 0, 0, 0),
        };
        let modal_cursor = match &app.modal {
            Some(
                Modal::Prompt { cursor, .. }
                | Modal::Finder { cursor, .. }
                | Modal::Palette { cursor, .. }
                | Modal::MoveTo { cursor, .. },
            ) => *cursor,
            _ => 0,
        };
        Self {
            pane: app.pane,
            show_help: app.show_help,
            help_scroll: app.help_scroll,
            settings_nav: app.settings_nav,
            settings_row: app.settings_row,
            show_theme: app.show_theme,
            theme_sel: app
                .theme_editor
                .as_ref()
                .map(|editor| editor.selected)
                .or_else(|| app.theme_picker.as_ref().map(|picker| picker.selected))
                .unwrap_or(0),
            hex_cursor: app
                .theme_editor
                .as_ref()
                .map(|editor| editor.hex_cursor)
                .unwrap_or(0),
            hex_edit: app
                .theme_editor
                .as_ref()
                .is_some_and(|editor| editor.editing_hex),
            has_modal: app.modal.is_some(),
            modal_sel,
            modal_q,
            modal_n,
            modal_cursor,
            prompt_kind,
            editor_mode: app.editor.mode,
            editor_cursor: app.editor.cursor(),
            editor_dirty: app.editor.dirty,
            editor_scroll: app.editor.scroll,
            editor_off: app.editor.scroll_off,
            editor_cmd: app.editor.cmdline.len(),
            cmd_cursor: app.editor.cmdline_cursor,
            editor_rel: app.editor.rel.clone(),
            editor_lines: app.editor.line_count(),
            editor_chars: app.editor.len_chars(),
            editor_visual_line: app.editor.visual_linewise(),
            tree_sel: app.tree.selected,
            tree_scroll: app.tree.scroll,
            tree_filter: app.tree.filter.len(),
            filter_cursor: app.tree.filter_cursor,
            tree_filtering: app.tree.filtering,
            tree_shape: app.tree.shape_key(),
            preview_scroll: app.preview_scroll,
            preview_visible: app.preview_visible,
            preview_read: app.preview_read,
            preview_row: app.preview_row,
            preview_visual: app.preview_visual,
            wrap_notes: app.wrap_notes,
            zen: app.zen,
            focus: app.focus,
            explore: app.explore,
            tree_split: app.tree_split,
            preview_split: app.preview_split,
            widen_tree: app.widen_tree,
            tree_hold: app.tree_hold,
            toasts: app.toasts.len(),
            leader: app.leader,
            git_state: app.git.state,
            ai_size: app.ai.size,
            ai_draft: app.ai.draft.len(),
            ai_cursor: app.ai.draft_cursor,
            ai_stream: app.ai.stream.len(),
            ai_scroll: app.ai.scroll,
            ai_transcript: app.ai.transcript.len(),
            busy: app.is_busy(),
            should_quit: app.should_quit,
        }
    }
}

fn is_clipboard_paste(k: &KeyEvent) -> bool {
    k.kind == KeyEventKind::Press
        && k.code == KeyCode::Char('v')
        && k.modifiers.contains(KeyModifiers::CONTROL)
        && !k.modifiers.contains(KeyModifiers::ALT)
        && !k.modifiers.contains(KeyModifiers::SHIFT)
}

fn dispatch_event(app: &mut App, evt: Event) -> Result<()> {
    match &evt {
        Event::Paste(text) => {
            app.paste_text(text);
            return Ok(());
        }
        Event::Key(k) if is_clipboard_paste(k) => {
            let allow_image = !app.show_help && !app.show_theme && app.modal.is_none();
            if allow_image && app.try_paste_clipboard_image() {
                return Ok(());
            }
            if let Some(text) = crate::images::clipboard_text() {
                app.paste_text(&text);
            }
            return Ok(());
        }
        _ => {}
    }
    if app.show_help {
        return handle_help(app, evt);
    }
    if app.show_theme {
        return handle_theme(app, evt);
    }
    if app.modal.is_some() {
        return handle_modal(app, evt);
    }

    match evt {
        Event::Key(k) => handle_key(app, k),
        Event::Mouse(m) => handle_mouse(app, m),
        _ => Ok(()),
    }
}

fn handle_help(app: &mut App, evt: Event) -> Result<()> {
    match evt {
        Event::Key(k) => match k.code {
            KeyCode::Char('q') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                app.request_quit(false);
            }
            KeyCode::F(1) | KeyCode::Esc => {
                app.show_help = false;
                app.help_scroll = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.help_scroll = app.help_scroll.saturating_add(1).min(app.help_scroll_max);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                app.help_scroll = app.help_scroll.saturating_sub(1);
            }
            KeyCode::PageDown => {
                app.help_scroll = app.help_scroll.saturating_add(10).min(app.help_scroll_max);
            }
            KeyCode::PageUp => {
                app.help_scroll = app.help_scroll.saturating_sub(10);
            }
            KeyCode::Home | KeyCode::Char('g') => app.help_scroll = 0,
            KeyCode::End | KeyCode::Char('G') => app.help_scroll = app.help_scroll_max,
            _ => {}
        },
        Event::Mouse(m) => match m.kind {
            MouseEventKind::ScrollUp => app.help_scroll = app.help_scroll.saturating_sub(3),
            MouseEventKind::ScrollDown => {
                app.help_scroll = app.help_scroll.saturating_add(3).min(app.help_scroll_max);
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

fn handle_theme(app: &mut App, evt: Event) -> Result<()> {
    if let Event::Key(k) = &evt {
        let quitting = matches!(
            app.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::Leave {
                    next: crate::app::LeaveNext::Quit,
                },
                ..
            })
        );
        if k.code == KeyCode::Char('q') && k.modifiers.contains(KeyModifiers::CONTROL) && !quitting
        {
            app.request_quit(false);
            if app.modal.is_some() {
                app.settings_modal = true;
            }
            return Ok(());
        }
    }
    if app.modal.is_some() {
        app.settings_modal = true;
        return handle_modal(app, evt);
    }
    app.settings_modal = false;
    match evt {
        Event::Key(k) => {
            if k.code == KeyCode::Char('q') && k.modifiers.contains(KeyModifiers::CONTROL) {
                app.request_quit(false);
                if app.modal.is_some() {
                    app.settings_modal = true;
                }
            } else if k.code == KeyCode::F(1) {
                close_theme(app, true);
            } else if k.code == KeyCode::PageDown {
                scroll_settings(app, 10);
            } else if k.code == KeyCode::PageUp {
                scroll_settings(app, -10);
            } else if !settings_section_key(app, k) {
                if app.settings_nav == crate::settings::HELP {
                    match k.code {
                        KeyCode::Esc => close_theme(app, true),
                        KeyCode::Down | KeyCode::Char('j') => scroll_settings(app, 1),
                        KeyCode::Up | KeyCode::Char('k') => scroll_settings(app, -1),
                        KeyCode::Home | KeyCode::Char('g') => app.help_scroll = 0,
                        KeyCode::End | KeyCode::Char('G') => app.help_scroll = app.help_scroll_max,
                        _ => {}
                    }
                } else if app.settings_nav == 0 {
                    if save_target_key(app, k) {
                        toggle_save_target(app);
                    } else if let Some(ek) = map_editor_key(k) {
                        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
                        if app.theme_editor.is_some() {
                            dispatch_theme_editor(app, ek, shift);
                        } else {
                            dispatch_theme_picker(app, ek);
                        }
                    }
                } else {
                    match k.code {
                        KeyCode::Esc => close_theme(app, true),
                        KeyCode::Down | KeyCode::Char('j') => crate::settings::move_row(app, 1),
                        KeyCode::Up | KeyCode::Char('k') => crate::settings::move_row(app, -1),
                        KeyCode::Home | KeyCode::Char('g') => {
                            crate::settings::move_row(app, isize::MIN);
                        }
                        KeyCode::End | KeyCode::Char('G') => {
                            crate::settings::move_row(app, isize::MAX);
                        }
                        KeyCode::Enter => crate::settings::activate(app),
                        _ => {}
                    }
                }
            }
        }
        Event::Mouse(m) => match m.kind {
            MouseEventKind::ScrollUp => scroll_settings(app, -3),
            MouseEventKind::ScrollDown => scroll_settings(app, 3),
            MouseEventKind::Down(MouseButton::Left)
                if !settings_nav_click(app, m.column, m.row) =>
            {
                place_hex_click(app, m.column, m.row);
            }
            _ => {}
        },
        _ => {}
    }
    Ok(())
}

fn handle_modal(app: &mut App, evt: Event) -> Result<()> {
    if let Event::Mouse(m) = evt {
        if matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) {
            place_modal_click(app, m.column, m.row);
        }
        return Ok(());
    }
    let Event::Key(k) = evt else {
        return Ok(());
    };
    if k.code == KeyCode::F(1) {
        app.show_settings_help();
        return Ok(());
    }
    if matches!(app.modal, Some(Modal::VaultPicker { .. })) {
        handle_picker_key(app, k);
    } else if matches!(app.modal, Some(Modal::Prompt { .. })) {
        handle_prompt_key(app, k);
    } else if matches!(app.modal, Some(Modal::Confirm { .. })) {
        handle_confirm_key(app, k);
    } else if matches!(app.modal, Some(Modal::Finder { .. })) {
        handle_finder_key(app, k);
    } else if matches!(app.modal, Some(Modal::Palette { .. })) {
        handle_palette_key(app, k);
    } else if matches!(app.modal, Some(Modal::LocalGraph { .. })) {
        handle_local_graph_key(app, k);
    } else if matches!(app.modal, Some(Modal::MoveTo { .. })) {
        handle_move_key(app, k);
    } else if matches!(app.modal, Some(Modal::Notice { .. }))
        && matches!(k.code, KeyCode::Esc | KeyCode::Enter)
    {
        if let Some(previous) = app.restore_modal.take() {
            app.modal = Some(*previous);
        } else {
            app.modal = None;
        }
    }
    Ok(())
}

fn handle_local_graph_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.modal = None,
        KeyCode::Tab => move_local_graph(app, 1),
        KeyCode::BackTab => move_local_graph(app, -1),
        KeyCode::Enter => open_local_graph_selection(app),
        _ => {}
    }
}

fn move_local_graph(app: &mut App, delta: isize) {
    let Some(Modal::LocalGraph { graph, selected }) = &mut app.modal else {
        return;
    };
    let paths = graph.cycle_paths();
    if paths.is_empty() {
        return;
    }
    let len = paths.len() as isize;
    *selected = ((*selected as isize + delta).rem_euclid(len)) as usize;
}

fn open_local_graph_selection(app: &mut App) {
    let Some(Modal::LocalGraph { graph, selected }) = &app.modal else {
        return;
    };
    let paths = graph.cycle_paths();
    let Some(path) = paths.get(*selected).cloned() else {
        return;
    };
    app.modal = None;
    app.open_file(std::path::PathBuf::from(&path));
    app.open_local_graph();
}

fn handle_picker_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.modal = None,
        KeyCode::Enter => app.activate_picker_selection(),
        KeyCode::Char('c') if k.modifiers.is_empty() => app.begin_vault_path(true),
        KeyCode::Char('o') if k.modifiers.is_empty() => app.begin_vault_path(false),
        KeyCode::Char('d') if k.modifiers.is_empty() => app.begin_forget_vault(),
        KeyCode::Down | KeyCode::Char('j') => move_picker(app, 1),
        KeyCode::Up | KeyCode::Char('k') => move_picker(app, -1),
        KeyCode::Home | KeyCode::Char('g') => {
            if let Some(Modal::VaultPicker { selected }) = &mut app.modal {
                *selected = 0;
            }
        }
        KeyCode::End | KeyCode::Char('G') => {
            let last = app.picker_len().saturating_sub(1);
            if let Some(Modal::VaultPicker { selected }) = &mut app.modal {
                *selected = last;
            }
        }
        _ => {}
    }
}

fn handle_prompt_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => {
            let save_as = matches!(
                app.modal,
                Some(Modal::Prompt {
                    kind: PromptKind::SaveAs,
                    ..
                })
            );
            if save_as {
                app.cancel_pending_place();
            } else {
                app.modal = None;
            }
        }
        KeyCode::Enter => app.submit_prompt(),
        _ => {
            if let Some(Modal::Prompt { draft, cursor, .. }) = &mut app.modal {
                apply_line(draft, cursor, k, true);
            }
        }
    }
}

fn handle_finder_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.modal = None,
        KeyCode::Enter => app.activate_finder(),
        KeyCode::Down => finder_move(app, 1),
        KeyCode::Up => finder_move(app, -1),
        KeyCode::Char('n') if k.modifiers.contains(KeyModifiers::CONTROL) => finder_move(app, 1),
        KeyCode::Char('p') if k.modifiers.contains(KeyModifiers::CONTROL) => finder_move(app, -1),
        _ => {
            let refresh = matches!(
                k.code,
                KeyCode::Backspace | KeyCode::Delete | KeyCode::Char(_)
            );
            let edited = if let Some(Modal::Finder { query, cursor, .. }) = &mut app.modal {
                apply_line(query, cursor, k, false)
            } else {
                false
            };
            if edited && refresh {
                app.refresh_finder();
            }
        }
    }
}

fn handle_palette_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.modal = None,
        KeyCode::Enter => app.activate_palette(),
        KeyCode::Down => palette_move(app, 1),
        KeyCode::Up => palette_move(app, -1),
        KeyCode::Char('n') if k.modifiers.contains(KeyModifiers::CONTROL) => palette_move(app, 1),
        KeyCode::Char('p') if k.modifiers.contains(KeyModifiers::CONTROL) => palette_move(app, -1),
        _ => {
            let refresh = matches!(
                k.code,
                KeyCode::Backspace | KeyCode::Delete | KeyCode::Char(_)
            );
            let edited = if let Some(Modal::Palette { query, cursor, .. }) = &mut app.modal {
                apply_line(query, cursor, k, false)
            } else {
                false
            };
            if edited && refresh {
                app.refresh_palette();
            }
        }
    }
}

fn palette_move(app: &mut App, delta: i32) {
    if let Some(Modal::Palette {
        selected, items, ..
    }) = &mut app.modal
    {
        if items.is_empty() {
            *selected = 0;
            return;
        }
        let next = *selected as i32 + delta;
        *selected = next.clamp(0, items.len() as i32 - 1) as usize;
    }
}

fn finder_move(app: &mut App, delta: i32) {
    if let Some(Modal::Finder { selected, hits, .. }) = &mut app.modal {
        if hits.is_empty() {
            *selected = 0;
            return;
        }
        let next = *selected as i32 + delta;
        *selected = next.clamp(0, hits.len() as i32 - 1) as usize;
    }
}

fn confirm_tag(kind: &ConfirmKind) -> usize {
    match kind {
        ConfirmKind::Delete { .. } => 1,
        ConfirmKind::Discard { .. } => 2,
        ConfirmKind::ReloadDisk { .. } => 3,
        ConfirmKind::AiSend => 4,
        ConfirmKind::ForgetVault { .. } => 5,
        ConfirmKind::CreateNote { .. } => 6,
        ConfirmKind::Leave { .. } => 7,
        ConfirmKind::DiskConflict { .. } => 8,
        ConfirmKind::AiReview => 9,
        ConfirmKind::SaveFailed { .. } => 10,
        ConfirmKind::MakeVault { .. } => 11,
        ConfirmKind::PlaceNote { .. } => 12,
        ConfirmKind::MoveReady { .. } => 13,
        ConfirmKind::MoveReview { .. } => 14,
        ConfirmKind::MoveCollision { .. } => 15,
        ConfirmKind::MoveBlocked { .. } => 16,
    }
}

fn handle_move_key(app: &mut App, k: KeyEvent) {
    match k.code {
        KeyCode::Esc => app.modal = None,
        KeyCode::Enter => app.accept_move_dest(),
        KeyCode::Down => app.move_picker(1),
        KeyCode::Up => app.move_picker(-1),
        _ => {
            if let Some(Modal::MoveTo {
                query,
                cursor,
                selected,
                ..
            }) = &mut app.modal
            {
                if apply_line(query, cursor, k, false) {
                    *selected = 0;
                }
            }
        }
    }
}

fn handle_confirm_key(app: &mut App, k: KeyEvent) {
    let kind = match &app.modal {
        Some(Modal::Confirm { kind, .. }) => kind.clone(),
        _ => return,
    };
    match k.code {
        KeyCode::Up => {
            app.modal_scroll = app.modal_scroll.saturating_sub(1);
            return;
        }
        KeyCode::Down => {
            app.modal_scroll = app.modal_scroll.saturating_add(1);
            return;
        }
        KeyCode::PageUp => {
            app.modal_scroll = app.modal_scroll.saturating_sub(8);
            return;
        }
        KeyCode::PageDown => {
            app.modal_scroll = app.modal_scroll.saturating_add(8);
            return;
        }
        _ => {}
    }
    match kind {
        ConfirmKind::Leave { .. } => match k.code {
            KeyCode::Char('s') | KeyCode::Char('S') => app.leave_save(),
            KeyCode::Char('d') | KeyCode::Char('D') => app.leave_discard(),
            KeyCode::Esc | KeyCode::Char('c') | KeyCode::Char('C') => app.leave_cancel(),
            _ => {}
        },
        ConfirmKind::DiskConflict { rel } => match k.code {
            KeyCode::Char('c') | KeyCode::Char('C') => app.compare_disk(&rel),
            KeyCode::Char('s') | KeyCode::Char('S') => app.save_conflict_copy(&rel),
            KeyCode::Char('r') | KeyCode::Char('R') => {
                app.modal = Some(Modal::Confirm {
                    kind: ConfirmKind::ReloadDisk { rel },
                    message: String::new(),
                });
                app.confirm_action();
            }
            KeyCode::Esc => app.modal = None,
            _ => {}
        },
        ConfirmKind::AiReview => match k.code {
            KeyCode::Char('o') | KeyCode::Char('O') => app.open_ai_original(),
            KeyCode::Char('c') | KeyCode::Char('C') => app.copy_held_ai(),
            KeyCode::Esc | KeyCode::Char('d') | KeyCode::Char('D') => app.dismiss_held_ai(),
            _ => {}
        },
        ConfirmKind::Delete { .. } => match k.code {
            KeyCode::Char('t') | KeyCode::Char('T') => app.confirm_action(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => app.modal = None,
            _ => {}
        },
        ConfirmKind::SaveFailed { rel } => match k.code {
            KeyCode::Char('r') | KeyCode::Char('R') => {
                app.save_note();
            }
            KeyCode::Char('s') | KeyCode::Char('S') => app.save_conflict_copy(&rel),
            KeyCode::Esc => {
                app.modal = app.restore_modal.take().map(|modal| *modal);
            }
            _ => {}
        },
        ConfirmKind::PlaceNote { .. } => match k.code {
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => app.confirm_action(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => app.cancel_pending_place(),
            _ => {}
        },
        ConfirmKind::MoveReady { .. } => match k.code {
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => app.apply_planned_move(),
            KeyCode::Char('r') | KeyCode::Char('R') => app.show_move_review(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => app.modal = None,
            _ => {}
        },
        ConfirmKind::MoveReview { .. } => match k.code {
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => app.apply_planned_move(),
            KeyCode::Esc => app.show_move_summary(),
            KeyCode::Char('n') | KeyCode::Char('N') => app.modal = None,
            _ => {}
        },
        ConfirmKind::MoveCollision { .. } => match k.code {
            KeyCode::Char('r') | KeyCode::Char('R') => app.begin_move_rename(),
            KeyCode::Char('f') | KeyCode::Char('F') => app.reopen_move_picker(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => app.modal = None,
            _ => {}
        },
        ConfirmKind::MoveBlocked { .. } => match k.code {
            KeyCode::Char('r') | KeyCode::Char('R') => app.retry_blocked_move(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => app.modal = None,
            _ => {}
        },
        _ => match k.code {
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                if let ConfirmKind::ReloadDisk { rel } = &kind {
                    app.keep_disk_version(rel);
                }
                app.modal = None;
            }
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => app.confirm_action(),
            _ => {}
        },
    }
}

enum ModalPaste {
    Prompt,
    Finder,
    Palette,
    Ignore,
}

impl App {
    /// Insert a bracketed paste or clipboard block at the focused caret.
    /// One call, one undo step in the note. Controls other than newline and
    /// tab are already stripped by `dd_edit`.
    pub fn paste_text(&mut self, raw: &str) {
        if self.show_help {
            return;
        }
        if self.show_theme {
            self.paste_theme_text(raw);
            return;
        }
        if self.modal.is_some() {
            self.paste_modal_text(raw);
            return;
        }
        let typing = self.pane == Pane::Editor
            && matches!(
                self.editor.mode,
                Mode::Insert | Mode::Command | Mode::Search
            );
        if typing {
            if self.editor.paste_text(raw) {
                self.leader = Leader::None;
            }
            return;
        }
        if self.tree.filtering {
            let text = sanitize_paste(raw, false);
            if text.is_empty() {
                return;
            }
            line_insert_str(&mut self.tree.filter, &mut self.tree.filter_cursor, &text);
            self.tree.selected = 0;
            self.leader = Leader::None;
            return;
        }
        if self.ai.expanded() && !self.preview_read && self.ai.rx.is_none() {
            let text = sanitize_paste(raw, false);
            if text.is_empty() {
                return;
            }
            line_insert_str(&mut self.ai.draft, &mut self.ai.draft_cursor, &text);
            self.leader = Leader::None;
            return;
        }
        if self.pane == Pane::Editor && !self.preview_read && self.editor.paste_text(raw) {
            self.leader = Leader::None;
        }
    }

    fn paste_theme_text(&mut self, raw: &str) {
        let Some(editor) = self.theme_editor.as_mut() else {
            return;
        };
        if !editor.editing_hex {
            return;
        }
        let text = sanitize_hex_paste(raw);
        if text.is_empty() {
            return;
        }
        line_insert_str(&mut editor.hex_draft, &mut editor.hex_cursor, &text);
    }

    fn paste_modal_text(&mut self, raw: &str) {
        let text = sanitize_paste(raw, false);
        let which = match &mut self.modal {
            Some(Modal::Prompt { draft, cursor, .. }) if !text.is_empty() => {
                line_insert_str(draft, cursor, &text);
                ModalPaste::Prompt
            }
            Some(Modal::Finder { query, cursor, .. }) if !text.is_empty() => {
                line_insert_str(query, cursor, &text);
                ModalPaste::Finder
            }
            Some(Modal::Palette { query, cursor, .. }) if !text.is_empty() => {
                line_insert_str(query, cursor, &text);
                ModalPaste::Palette
            }
            Some(Modal::MoveTo {
                query,
                cursor,
                selected,
                ..
            }) if !text.is_empty() => {
                line_insert_str(query, cursor, &text);
                *selected = 0;
                ModalPaste::Ignore
            }
            Some(_) => ModalPaste::Ignore,
            None => return,
        };
        self.leader = Leader::None;
        match which {
            ModalPaste::Finder => self.refresh_finder(),
            ModalPaste::Palette => self.refresh_palette(),
            ModalPaste::Prompt | ModalPaste::Ignore => {}
        }
    }
}

fn move_picker(app: &mut App, delta: i32) {
    let n = app.picker_len();
    let Some(Modal::VaultPicker { selected }) = &mut app.modal else {
        return;
    };
    if n == 0 {
        return;
    }
    let next = *selected as i32 + delta;
    *selected = next.clamp(0, n as i32 - 1) as usize;
}

fn handle_key(app: &mut App, k: KeyEvent) -> Result<()> {
    if k.code == KeyCode::Char('q') && k.modifiers.contains(KeyModifiers::CONTROL) {
        app.leader = Leader::None;
        app.request_quit(false);
        return Ok(());
    }
    if k.code == KeyCode::Char('s') && k.modifiers.contains(KeyModifiers::CONTROL) {
        app.save_note();
        return Ok(());
    }
    if k.code == KeyCode::Enter && k.modifiers.contains(KeyModifiers::CONTROL) {
        app.leader = Leader::None;
        if app.pane == Pane::Preview || app.preview_read {
            app.open_external_on_preview_row();
        } else {
            app.open_external_at_caret();
        }
        return Ok(());
    }
    if k.code == KeyCode::F(1) {
        app.leader = Leader::None;
        app.open_theme_ui();
        return Ok(());
    }

    let typing = app.pane == Pane::Editor
        && matches!(app.editor.mode, Mode::Insert | Mode::Command | Mode::Search);

    if typing {
        if let Some(ek) = map_edit_key(k) {
            let action = app.editor.handle(ek);
            app.apply_editor_action(action);
        }
        return Ok(());
    }

    if k.modifiers.contains(KeyModifiers::CONTROL) {
        match k.code {
            KeyCode::Char('o') => {
                app.leader = Leader::None;
                app.jump_back();
                return Ok(());
            }
            KeyCode::Char('i') => {
                app.leader = Leader::None;
                app.jump_forward();
                return Ok(());
            }
            _ => {}
        }
    }

    if app.tree.filtering {
        return handle_filter_key(app, k);
    }

    if app.leader != Leader::None {
        match (app.leader, k.code) {
            (Leader::Space, KeyCode::Char('P')) => app.toggle_preview_read(),
            (Leader::Space, KeyCode::Char('p')) if k.modifiers.contains(KeyModifiers::SHIFT) => {
                app.toggle_preview_read()
            }
            (Leader::Space, KeyCode::Char('p')) => app.toggle_preview(),
            (Leader::Space, KeyCode::Char('v')) => app.leader = Leader::SpaceV,
            (Leader::SpaceV, KeyCode::Char('v')) => app.open_picker(),
            (Leader::Space, KeyCode::Char('f')) => app.leader = Leader::SpaceF,
            (Leader::SpaceF, KeyCode::Char('f')) => app.open_finder(FinderKind::Files),
            (Leader::Space, KeyCode::Char('s')) => app.leader = Leader::SpaceS,
            (Leader::SpaceS, KeyCode::Char('g')) => app.open_finder(FinderKind::Content),
            (Leader::Space, KeyCode::Char('t')) => app.leader = Leader::SpaceT,
            (Leader::SpaceT, KeyCode::Char('g')) => app.open_finder(FinderKind::Tags),
            (Leader::Space, KeyCode::Char('b')) => app.leader = Leader::SpaceB,
            (Leader::SpaceB, KeyCode::Char('l')) => app.open_finder(FinderKind::Backlinks),
            (Leader::SpaceB, KeyCode::Char('m')) => app.open_finder(FinderKind::LinkMap),
            (Leader::Space, KeyCode::Char('n')) => app.leader = Leader::SpaceN,
            (Leader::SpaceN, KeyCode::Char('d')) => app.open_daily(),
            (Leader::Space, KeyCode::Char(' ')) => app.open_palette(),
            (Leader::Space, KeyCode::Char('a')) => app.leader = Leader::SpaceA,
            (Leader::SpaceA, KeyCode::Char('i')) => app.cycle_ai_card(),
            (Leader::Space, KeyCode::Char('z')) => app.toggle_focus(),
            (Leader::Space, KeyCode::Char('h')) => app.toggle_zen(),
            (Leader::Space, KeyCode::Char('e')) => app.toggle_explore(),
            (Leader::Space, KeyCode::Char('g')) => app.open_local_graph(),
            (Leader::Space, KeyCode::Esc)
            | (Leader::SpaceV, KeyCode::Esc)
            | (Leader::SpaceN, KeyCode::Esc)
            | (Leader::SpaceB, KeyCode::Esc)
            | (Leader::SpaceA, KeyCode::Esc) => {
                app.leader = Leader::None;
            }
            _ => app.leader = Leader::None,
        }
        return Ok(());
    }

    if k.code == KeyCode::Char(' ')
        && !k.modifiers.contains(KeyModifiers::CONTROL)
        && !(app.ai.expanded() && !app.ai.draft.is_empty())
    {
        app.leader = Leader::Space;
        return Ok(());
    }

    if app.ai.expanded() && !app.preview_read {
        app.handle_ai_key(k);
        return Ok(());
    }

    if app.vault.is_none() && k.modifiers.is_empty() {
        match k.code {
            KeyCode::Char('c') => {
                app.begin_vault_path(true);
                return Ok(());
            }
            KeyCode::Char('o') => {
                app.begin_vault_path(false);
                return Ok(());
            }
            _ => {}
        }
    }

    match k.code {
        KeyCode::Tab => app.cycle_pane(),
        _ if app.pane == Pane::Tree => handle_tree_key(app, k),
        _ if app.pane == Pane::Editor => {
            if app.editor_is_blank() && k.modifiers.is_empty() {
                match k.code {
                    KeyCode::Char('n') => {
                        app.begin_new_note();
                        return Ok(());
                    }
                    KeyCode::Char('t') => {
                        app.offer_daily();
                        return Ok(());
                    }
                    _ => {}
                }
            }
            if let Some(ek) = map_edit_key(k) {
                let action = app.editor.handle(ek);
                app.apply_editor_action(action);
            }
        }
        _ if app.pane == Pane::Preview => handle_preview_key(app, k),
        _ => {}
    }
    Ok(())
}

fn map_edit_key(k: KeyEvent) -> Option<EditKey> {
    if k.modifiers.contains(KeyModifiers::CONTROL) {
        return match k.code {
            KeyCode::Char(c) => Some(EditKey::Ctrl(c)),
            _ => None,
        };
    }
    Some(match k.code {
        KeyCode::Char(c) => EditKey::Char(c),
        KeyCode::Esc => EditKey::Esc,
        KeyCode::Enter => EditKey::Enter,
        KeyCode::Backspace => EditKey::Backspace,
        KeyCode::Delete => EditKey::Delete,
        KeyCode::Tab => EditKey::Tab,
        KeyCode::Up => EditKey::Up,
        KeyCode::Down => EditKey::Down,
        KeyCode::Left => EditKey::Left,
        KeyCode::Right => EditKey::Right,
        KeyCode::Home => EditKey::Home,
        KeyCode::End => EditKey::End,
        KeyCode::PageUp => EditKey::PageUp,
        KeyCode::PageDown => EditKey::PageDown,
        _ => return None,
    })
}

fn handle_filter_key(app: &mut App, k: KeyEvent) -> Result<()> {
    match k.code {
        KeyCode::Esc => app.tree.cancel_filter(),
        KeyCode::Up => app.tree.move_by(-1),
        KeyCode::Down => app.tree.move_by(1),
        KeyCode::Enter => {
            if let Some(rel) = app.tree.accept_filter() {
                app.open_file(rel);
            }
        }
        _ => {
            let edited = apply_line(&mut app.tree.filter, &mut app.tree.filter_cursor, k, true);
            if edited
                && matches!(
                    k.code,
                    KeyCode::Backspace | KeyCode::Delete | KeyCode::Char(_)
                )
            {
                app.tree.selected = 0;
            }
        }
    }
    Ok(())
}

fn handle_preview_key(app: &mut App, k: KeyEvent) {
    if app.preview_read {
        handle_preview_read_key(app, k);
        return;
    }
    match k.code {
        KeyCode::Down | KeyCode::Char('j') => {
            app.preview_scroll = app.preview_scroll.saturating_add(1);
        }
        KeyCode::Up | KeyCode::Char('k') => {
            app.preview_scroll = app.preview_scroll.saturating_sub(1);
        }
        KeyCode::PageDown => {
            app.preview_scroll = app.preview_scroll.saturating_add(10);
        }
        KeyCode::PageUp => {
            app.preview_scroll = app.preview_scroll.saturating_sub(10);
        }
        KeyCode::Home | KeyCode::Char('g') => app.preview_scroll = 0,
        KeyCode::End | KeyCode::Char('G') => app.preview_scroll = u16::MAX,
        _ => {}
    }
}

fn handle_preview_read_key(app: &mut App, k: KeyEvent) {
    let page = (app.preview_inner.height as isize).max(1);
    match k.code {
        KeyCode::Esc => {
            if app.preview_visual.is_some() {
                app.preview_visual = None;
            } else {
                app.toggle_preview_read();
            }
        }
        KeyCode::Char('v') => {
            if app.preview_visual.is_some() {
                app.preview_visual = None;
            } else {
                app.preview_visual = Some(app.preview_row);
            }
        }
        KeyCode::Char('y') => app.yank_preview(),
        KeyCode::Down | KeyCode::Char('j') => app.move_preview_by(1),
        KeyCode::Up | KeyCode::Char('k') => app.move_preview_by(-1),
        KeyCode::PageDown => app.move_preview_by(page),
        KeyCode::PageUp => app.move_preview_by(-page),
        KeyCode::Home | KeyCode::Char('g') => {
            app.preview_row = 0;
            app.reveal_preview_cursor();
        }
        KeyCode::End | KeyCode::Char('G') => {
            app.preview_row = app.preview_lines.len().saturating_sub(1);
            app.reveal_preview_cursor();
        }
        _ => {}
    }
}

fn handle_tree_key(app: &mut App, k: KeyEvent) {
    let page = (app.tree_inner.height as i32).max(1);
    match k.code {
        KeyCode::Down | KeyCode::Char('j') => app.tree.move_by(1),
        KeyCode::Up | KeyCode::Char('k') => app.tree.move_by(-1),
        KeyCode::PageDown => app.tree.move_by(page),
        KeyCode::PageUp => app.tree.move_by(-page),
        KeyCode::Home | KeyCode::Char('g') => app.tree.jump_home(),
        KeyCode::End | KeyCode::Char('G') => app.tree.jump_end(),
        KeyCode::Char('h') | KeyCode::Left => app.tree.leave(),
        KeyCode::Char('l') | KeyCode::Right => app.tree.enter(),
        KeyCode::Enter => app.tree_activate(),
        KeyCode::Esc => app.leave_tree(),
        KeyCode::Char('/') => app.tree.begin_filter(),
        KeyCode::Char('a') => app.begin_new_entry(),
        KeyCode::Char('r') => app.begin_rename(),
        KeyCode::Char('d') => app.begin_delete(),
        KeyCode::Char('m') => app.begin_move(),
        _ => {}
    }
}

fn handle_mouse(app: &mut App, m: MouseEvent) -> Result<()> {
    match m.kind {
        MouseEventKind::Drag(MouseButton::Left) if app.split_drag.is_some() => {
            apply_split_drag(app, m.column, m.row);
        }
        MouseEventKind::Up(MouseButton::Left) if app.split_drag.is_some() => {
            app.split_drag = None;
            app.save_session();
        }
        MouseEventKind::Down(MouseButton::Left) if hit_tree_split(app, m.column, m.row) => {
            app.split_drag = Some(SplitDrag::Tree);
            apply_split_drag(app, m.column, m.row);
        }
        MouseEventKind::Down(MouseButton::Left) if hit_preview_split(app, m.column, m.row) => {
            app.split_drag = Some(SplitDrag::Preview);
            apply_split_drag(app, m.column, m.row);
        }
        MouseEventKind::Drag(MouseButton::Left) if app.mouse_drag.is_some() => {
            app.mouse_editor_drag(m.column, m.row);
        }
        MouseEventKind::Up(MouseButton::Left) if app.mouse_drag.is_some() => {
            app.mouse_editor_up();
        }
        MouseEventKind::Down(MouseButton::Left)
            if text_click(app.cmd_line, &app.editor.cmdline, m.column, m.row).is_some() =>
        {
            if let Some(at) = text_click(app.cmd_line, &app.editor.cmdline, m.column, m.row) {
                app.pane = Pane::Editor;
                app.editor.cmdline_cursor = at;
            }
        }
        MouseEventKind::Down(MouseButton::Left)
            if text_click(app.ai_line, &app.ai.draft, m.column, m.row).is_some() =>
        {
            if let Some(at) = text_click(app.ai_line, &app.ai.draft, m.column, m.row) {
                app.ai.draft_cursor = at;
            }
        }
        MouseEventKind::Down(MouseButton::Left) if contains(app.ai.area, m.column, m.row) => {
            if !app.ai.expanded() {
                app.cycle_ai_card();
            }
        }
        MouseEventKind::ScrollUp if contains(app.tree_area, m.column, m.row) => {
            app.tree.scroll = app.tree.scroll.saturating_sub(3);
        }
        MouseEventKind::ScrollDown if contains(app.tree_area, m.column, m.row) => {
            let visible = app.tree_inner.height as usize;
            let max = app.tree.visible().len().saturating_sub(visible.max(1));
            app.tree.scroll = (app.tree.scroll + 3).min(max);
        }
        MouseEventKind::Down(MouseButton::Right) if contains(app.tree_area, m.column, m.row) => {
            app.pane = Pane::Tree;
            if contains(app.tree_inner, m.column, m.row) {
                let idx = app.tree.scroll + (m.row.saturating_sub(app.tree_inner.y)) as usize;
                let rows = app.tree.visible();
                if let Some(row) = rows.get(idx) {
                    app.tree.selected = idx;
                    app.last_click = None;
                    if !row.root && row.kind != dd_vault_core::NodeKind::Dir {
                        app.begin_move();
                    }
                }
            }
        }
        MouseEventKind::Down(MouseButton::Left) if contains(app.tree_area, m.column, m.row) => {
            app.pane = Pane::Tree;
            if contains(app.tree_inner, m.column, m.row) {
                let idx = app.tree.scroll + (m.row.saturating_sub(app.tree_inner.y)) as usize;
                let rows = app.tree.visible();
                if let Some(row) = rows.get(idx) {
                    let prefix = row.prefix.chars().count() as u16;
                    let local_x = m.column.saturating_sub(app.tree_inner.x);
                    let triangle = local_x < prefix;
                    let rel = row.rel.clone();
                    let now = Instant::now();
                    let same = app.last_click.as_ref().is_some_and(|(prev, part, at)| {
                        prev == &rel
                            && *part == triangle
                            && now.duration_since(*at).as_millis() < DOUBLE_CLICK_MS
                    });
                    app.tree.selected = idx;
                    app.last_click = Some((rel, triangle, now));
                    if triangle && !same {
                        app.tree.toggle_at(idx);
                    } else if !triangle && same {
                        app.tree_activate();
                    }
                }
            }
        }
        MouseEventKind::ScrollUp if contains(app.preview_area, m.column, m.row) => {
            app.pane = Pane::Preview;
            if app.preview_read {
                app.move_preview_by(-3);
            } else {
                app.preview_scroll = app.preview_scroll.saturating_sub(3);
            }
        }
        MouseEventKind::ScrollDown if contains(app.preview_area, m.column, m.row) => {
            app.pane = Pane::Preview;
            if app.preview_read {
                app.move_preview_by(3);
            } else {
                app.preview_scroll = app.preview_scroll.saturating_add(3);
            }
        }
        MouseEventKind::Down(MouseButton::Left) if contains(app.preview_area, m.column, m.row) => {
            app.pane = Pane::Preview;
            if m.modifiers.contains(KeyModifiers::CONTROL) {
                app.open_external_at_preview(m.column, m.row);
            } else {
                if app.preview_read && contains(app.preview_inner, m.column, m.row) {
                    let row = m.row.saturating_sub(app.preview_inner.y) as usize
                        + app.preview_scroll as usize;
                    app.preview_row = row;
                }
                app.preview_follow_at(m.column, m.row);
            }
        }
        MouseEventKind::ScrollUp if contains(app.editor_area, m.column, m.row) => {
            app.pane = Pane::Editor;
            let height = app.editor_text_rows();
            let width = app.editor_wrap_width();
            app.editor.scroll_wrapped(-3, height, width);
        }
        MouseEventKind::ScrollDown if contains(app.editor_area, m.column, m.row) => {
            app.pane = Pane::Editor;
            let height = app.editor_text_rows();
            let width = app.editor_wrap_width();
            app.editor.scroll_wrapped(3, height, width);
        }
        MouseEventKind::Down(MouseButton::Left) if contains(app.editor_inner, m.column, m.row) => {
            app.pane = Pane::Editor;
            if m.modifiers.contains(KeyModifiers::CONTROL) {
                if let Some((line, col, false)) = app.editor_hit(m.column, m.row) {
                    app.editor.click_to(line, col);
                    app.open_external_at_caret();
                }
            } else {
                app.mouse_editor_down(m.column, m.row);
            }
        }
        MouseEventKind::Down(MouseButton::Left) if contains(app.editor_area, m.column, m.row) => {
            app.pane = Pane::Editor;
        }
        _ => {}
    }
    Ok(())
}

impl App {
    fn editor_hit(&self, x: u16, y: u16) -> Option<(usize, usize, bool)> {
        if self.editor.rel.is_none() || self.editor_inner.height == 0 {
            return None;
        }
        let text_h = self.editor_text_rows();
        if text_h == 0 {
            return None;
        }
        let inner = self.editor_inner;
        let row = y.saturating_sub(inner.y) as usize;
        if row >= text_h {
            return None;
        }
        let gutter = self.editor.gutter_cols();
        let dx = x.saturating_sub(inner.x);
        let in_gutter = dx < gutter;
        let content_col = if in_gutter { 0 } else { (dx - gutter) as usize };
        let (line, col) = self
            .editor
            .hit_wrapped(row, content_col, self.editor_wrap_width());
        Some((line, if in_gutter { 0 } else { col }, in_gutter))
    }

    pub fn mouse_editor_down(&mut self, x: u16, y: u16) {
        let Some((line, col, in_gutter)) = self.editor_hit(x, y) else {
            return;
        };
        if in_gutter {
            self.editor.begin_mouse_select(line, 0, true);
            self.mouse_drag = Some(MouseDrag {
                start_line: line,
                start_col: 0,
                linewise: true,
                moved: true,
            });
        } else {
            self.editor.click_to(line, col);
            self.mouse_drag = Some(MouseDrag {
                start_line: line,
                start_col: col,
                linewise: false,
                moved: false,
            });
        }
    }

    pub fn mouse_editor_drag(&mut self, x: u16, y: u16) {
        let Some(mut drag) = self.mouse_drag else {
            return;
        };
        let Some((line, col, _)) = self.editor_hit_clamped(x, y) else {
            return;
        };
        if !drag.linewise && !drag.moved && (line != drag.start_line || col != drag.start_col) {
            self.editor
                .begin_mouse_select(drag.start_line, drag.start_col, false);
            drag.moved = true;
        }
        if drag.moved || drag.linewise {
            self.editor.update_mouse_select(line, col);
        }
        self.mouse_drag = Some(drag);
    }

    pub fn mouse_editor_up(&mut self) {
        if self.mouse_drag.take().is_some() {
            self.editor.finish_mouse_select();
        }
    }

    fn editor_hit_clamped(&self, x: u16, y: u16) -> Option<(usize, usize, bool)> {
        if self.editor.rel.is_none() || self.editor_inner.height == 0 {
            return None;
        }
        let inner = self.editor_inner;
        let text_h = self.editor_text_rows().max(1);
        let y = y.clamp(inner.y, inner.y.saturating_add((text_h - 1) as u16));
        let x = x.clamp(
            inner.x,
            inner.x.saturating_add(inner.width.saturating_sub(1)),
        );
        self.editor_hit(x, y)
    }
}

fn editing_theme_hex(app: &App) -> bool {
    app.theme_editor
        .as_ref()
        .is_some_and(|editor| editor.editing_hex)
}

/// Tab, Shift-Tab, `[`, and `]` change the settings page.
/// A hex field keeps the brackets. Tab still moves the section.
fn settings_section_key(app: &mut App, k: KeyEvent) -> bool {
    let Some(dir) = settings_section_dir(k) else {
        return false;
    };
    let tab = matches!(k.code, KeyCode::Tab | KeyCode::BackTab);
    if !tab && editing_theme_hex(app) {
        return false;
    }
    let next = (app.settings_nav as isize + dir).clamp(0, crate::settings::LAST as isize) as u8;
    if next != app.settings_nav {
        app.settings_nav = next;
        app.settings_row = 0;
        app.help_scroll = 0;
        app.settings_follow = true;
    }
    true
}

fn settings_section_dir(k: KeyEvent) -> Option<isize> {
    if k.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(k.code, KeyCode::Tab | KeyCode::BackTab)
    {
        return None;
    }
    match k.code {
        KeyCode::BackTab => Some(-1),
        KeyCode::Tab => {
            if k.modifiers.contains(KeyModifiers::SHIFT) {
                Some(-1)
            } else {
                Some(1)
            }
        }
        KeyCode::Char(']') => Some(1),
        KeyCode::Char('[') => Some(-1),
        _ => None,
    }
}

fn save_target_key(app: &App, k: KeyEvent) -> bool {
    if editing_theme_hex(app) || k.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    matches!(k.code, KeyCode::Char('t') | KeyCode::Char('T'))
}

fn toggle_save_target(app: &mut App) {
    let from_editor = if let Some(editor) = app.theme_editor.as_mut() {
        editor.save_target = editor.save_target.toggled();
        Some(editor.save_target)
    } else {
        None
    };
    if let Some(target) = from_editor {
        if let Some(picker) = app.theme_picker.as_mut() {
            picker.save_target = target;
        }
        return;
    }
    if let Some(picker) = app.theme_picker.as_mut() {
        picker.save_target = picker.save_target.toggled();
    }
}

fn settings_nav_click(app: &mut App, col: u16, row: u16) -> bool {
    let area = app.settings_nav_area;
    if area.width == 0 || area.height == 0 {
        return false;
    }
    let inside = col >= area.x
        && row >= area.y
        && col < area.x.saturating_add(area.width)
        && row < area.y.saturating_add(area.height);
    if !inside {
        return false;
    }
    let rel = usize::from(row.saturating_sub(area.y));
    if rel >= crate::settings::NAV.len() {
        return true;
    }
    app.settings_nav = rel as u8;
    app.settings_row = 0;
    app.help_scroll = 0;
    app.settings_follow = true;
    true
}

fn scroll_settings(app: &mut App, delta: i32) {
    app.settings_follow = false;
    if delta < 0 {
        app.help_scroll = app.help_scroll.saturating_sub(delta.unsigned_abs() as u16);
    } else {
        app.help_scroll = app
            .help_scroll
            .saturating_add(delta as u16)
            .min(app.help_scroll_max);
    }
}

fn theme_motion(key: ldnddev_theme::EditorKey) -> bool {
    matches!(
        key,
        ldnddev_theme::EditorKey::Down
            | ldnddev_theme::EditorKey::Up
            | ldnddev_theme::EditorKey::Char('j')
            | ldnddev_theme::EditorKey::Char('k')
            | ldnddev_theme::EditorKey::Char('g')
            | ldnddev_theme::EditorKey::Char('G')
    )
}

fn preview_theme_row(app: &mut App) {
    let outcome = {
        let Some(picker) = app.theme_picker.as_mut() else {
            return;
        };
        picker.preview_selected()
    };
    match outcome {
        ldnddev_theme::PickerOutcome::Applied => {
            if let Some(picker) = &app.theme_picker {
                apply_palette(&mut app.theme, &picker.palette);
            }
        }
        ldnddev_theme::PickerOutcome::Error(msg) => app.push_toast(ToastLevel::Error, msg),
        _ => {}
    }
}

fn dispatch_theme_picker(app: &mut App, ek: ldnddev_theme::EditorKey) {
    let outcome = {
        let Some(picker) = app.theme_picker.as_mut() else {
            return;
        };
        picker.handle(ek)
    };
    match outcome {
        ldnddev_theme::PickerOutcome::Applied => {
            if let Some(picker) = &app.theme_picker {
                apply_palette(&mut app.theme, &picker.palette);
            }
        }
        ldnddev_theme::PickerOutcome::EditColors => {
            let Some(picker) = app.theme_picker.as_ref() else {
                return;
            };
            let mut editor =
                ldnddev_theme::ThemeEditor::new(picker.palette.clone(), extra_theme_fields());
            editor.save_target = picker.save_target;
            app.theme_editor = Some(editor);
        }
        ldnddev_theme::PickerOutcome::RequestSave => {
            let saved = app
                .theme_picker
                .as_ref()
                .map(|picker| (picker.palette.clone(), picker.save_target));
            if let Some((palette, target)) = saved {
                save_theme_palette(app, &palette, target);
            }
        }
        ldnddev_theme::PickerOutcome::Error(msg) => {
            app.push_toast(ToastLevel::Error, msg);
        }
        ldnddev_theme::PickerOutcome::Closed { .. } => close_theme(app, true),
        ldnddev_theme::PickerOutcome::None => {
            if theme_motion(ek) {
                preview_theme_row(app);
                app.settings_follow = true;
            }
        }
    }
}

fn save_theme_palette(
    app: &mut App,
    palette: &ldnddev_theme::Palette,
    target: ldnddev_theme::ThemeSaveTarget,
) {
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let fields = app
        .theme_editor
        .as_ref()
        .map(|editor| editor.fields.clone())
        .unwrap_or_else(|| {
            let mut fields = ldnddev_theme::COLOR_FIELDS.to_vec();
            for extra in extra_theme_fields() {
                if !fields.iter().any(|field| field.key == extra.key) {
                    fields.push(*extra);
                }
            }
            fields
        });
    match ldnddev_theme::save_theme(
        palette,
        &root,
        THEME_FILENAME,
        target,
        ldnddev_theme::default_config_home().as_deref(),
        &fields,
    ) {
        Ok(path) => {
            apply_palette(&mut app.theme, palette);
            app.theme.source = match target {
                ldnddev_theme::ThemeSaveTarget::Local => ldnddev_theme::ThemeSource::Local,
                ldnddev_theme::ThemeSaveTarget::Global => ldnddev_theme::ThemeSource::Global,
            };
            app.follow_stamp = ldnddev_theme::follow_stamp(&app.omarchy_paths);
            app.theme_editor = None;
            app.theme_picker = None;
            app.show_theme = false;
            app.push_toast(
                ToastLevel::Success,
                format!("Theme saved ({})", path.display()),
            );
        }
        Err(err) => {
            app.push_toast(ToastLevel::Error, format!("Theme save failed: {err}"));
        }
    }
}

fn dispatch_theme_editor(app: &mut App, ek: ldnddev_theme::EditorKey, shift: bool) {
    let outcome = {
        let Some(editor) = app.theme_editor.as_mut() else {
            return;
        };
        editor.handle(ek, shift)
    };
    match outcome {
        ldnddev_theme::EditorOutcome::PaletteChanged => {
            if let Some(editor) = &app.theme_editor {
                if let Some(picker) = app.theme_picker.as_mut() {
                    picker.palette = editor.palette.clone();
                    picker.save_target = editor.save_target;
                }
                apply_palette(&mut app.theme, &editor.palette);
            }
        }
        ldnddev_theme::EditorOutcome::RequestSave => {
            if let Some(editor) = app.theme_editor.as_ref() {
                let palette = editor.palette.clone();
                let target = editor.save_target;
                save_theme_palette(app, &palette, target);
            }
        }
        ldnddev_theme::EditorOutcome::Closed { .. } => {
            if app.theme_picker.is_some() {
                if let Some(editor) = app.theme_editor.take() {
                    if let Some(picker) = app.theme_picker.as_mut() {
                        picker.palette = editor.palette.clone();
                        picker.save_target = editor.save_target;
                    }
                    apply_palette(&mut app.theme, &editor.palette);
                }
            } else {
                close_theme(app, true);
            }
        }
        ldnddev_theme::EditorOutcome::HexError(msg) => {
            app.push_toast(ToastLevel::Error, msg);
        }
        ldnddev_theme::EditorOutcome::None => {
            let editing = app
                .theme_editor
                .as_ref()
                .is_some_and(|editor| editor.editing_hex);
            if theme_motion(ek) && !editing {
                app.settings_follow = true;
            }
        }
    }
}

fn close_theme(app: &mut App, revert: bool) {
    if revert {
        if let Some(picker) = app.theme_picker.as_ref() {
            let palette = picker.revert_palette();
            apply_palette(&mut app.theme, &palette);
        } else if let Some(mut editor) = app.theme_editor.take() {
            editor.revert();
            apply_palette(&mut app.theme, &editor.palette);
        }
    }
    app.theme_picker = None;
    app.theme_editor = None;
    app.show_theme = false;
    app.show_help = false;
    app.settings_jump_help = false;
    app.settings_follow = false;
    app.settings_nav = 0;
    app.settings_row = 0;
    app.settings_modal = false;
    app.help_scroll = 0;
}

fn map_editor_key(k: KeyEvent) -> Option<ldnddev_theme::EditorKey> {
    Some(match k.code {
        KeyCode::Up => ldnddev_theme::EditorKey::Up,
        KeyCode::Down => ldnddev_theme::EditorKey::Down,
        KeyCode::Left => ldnddev_theme::EditorKey::Left,
        KeyCode::Right => ldnddev_theme::EditorKey::Right,
        KeyCode::Tab => ldnddev_theme::EditorKey::Tab,
        KeyCode::Enter => ldnddev_theme::EditorKey::Enter,
        KeyCode::Esc => ldnddev_theme::EditorKey::Esc,
        KeyCode::Backspace => ldnddev_theme::EditorKey::Backspace,
        KeyCode::Delete => ldnddev_theme::EditorKey::Delete,
        KeyCode::Home => ldnddev_theme::EditorKey::Home,
        KeyCode::End => ldnddev_theme::EditorKey::End,
        KeyCode::Char(c) => ldnddev_theme::EditorKey::Char(c),
        _ => return None,
    })
}

fn hit_tree_split(app: &App, x: u16, y: u16) -> bool {
    if app.tree_area.width == 0 {
        return false;
    }
    let edge = app.tree_area.x + app.tree_area.width.saturating_sub(1);
    y >= app.tree_area.y
        && y < app.tree_area.y + app.tree_area.height
        && (x == edge || x == edge.saturating_add(1))
}

fn hit_preview_split(app: &App, x: u16, y: u16) -> bool {
    if app.preview_area.height == 0 || app.editor_area.height == 0 {
        return false;
    }
    let edge = app.editor_area.y + app.editor_area.height.saturating_sub(1);
    let x0 = app.editor_area.x.min(app.preview_area.x);
    let x1 = (app.editor_area.x + app.editor_area.width)
        .max(app.preview_area.x + app.preview_area.width);
    x >= x0 && x < x1 && (y == edge || y == app.preview_area.y)
}

fn apply_split_drag(app: &mut App, x: u16, y: u16) {
    match app.split_drag {
        Some(SplitDrag::Tree) => {
            let origin = app.tree_area.x;
            let max = app.body_width.saturating_sub(20).max(12);
            app.tree_split = x.saturating_sub(origin).clamp(12, max);
            app.tree_hold = true;
        }
        Some(SplitDrag::Preview) => {
            let bottom = app.preview_area.y + app.preview_area.height;
            let max = bottom
                .saturating_sub(app.editor_area.y.saturating_add(3))
                .max(4);
            app.preview_split = bottom.saturating_sub(y).clamp(4, max);
        }
        None => {}
    }
}

fn contains(area: ratatui::layout::Rect, x: u16, y: u16) -> bool {
    x >= area.x && x < area.x + area.width && y >= area.y && y < area.y + area.height
}

/// Up and Down move to the ends when `vertical` is set. A list field leaves them alone.
fn apply_line(text: &mut String, cursor: &mut usize, k: KeyEvent, vertical: bool) -> bool {
    if k.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    match k.code {
        KeyCode::Backspace => {
            line_backspace(text, cursor);
            true
        }
        KeyCode::Delete => {
            line_delete(text, cursor);
            true
        }
        KeyCode::Left => {
            line_left(cursor);
            true
        }
        KeyCode::Right => {
            line_right(text, cursor);
            true
        }
        KeyCode::Home => {
            line_home(cursor);
            true
        }
        KeyCode::End => {
            line_end(text, cursor);
            true
        }
        KeyCode::Up if vertical => {
            line_home(cursor);
            true
        }
        KeyCode::Down if vertical => {
            line_end(text, cursor);
            true
        }
        KeyCode::Char(c) if !c.is_control() => {
            line_insert(text, cursor, c);
            true
        }
        _ => false,
    }
}

fn text_click(line: crate::app::TextLine, text: &str, col: u16, row: u16) -> Option<usize> {
    if line.area.width == 0 || !contains(line.area, col, row) {
        return None;
    }
    let local = col.saturating_sub(line.area.x).saturating_sub(line.prefix) as usize;
    Some(line_click(text, local))
}

fn place_modal_click(app: &mut App, col: u16, row: u16) {
    if matches!(app.modal, Some(Modal::MoveTo { .. })) {
        if let Some((_, index)) = app
            .move_rows
            .iter()
            .find(|(rect, _)| contains(*rect, col, row))
        {
            if let Some(Modal::MoveTo { selected, .. }) = &mut app.modal {
                *selected = *index;
            }
            return;
        }
    }
    match &mut app.modal {
        Some(Modal::Prompt { draft, cursor, .. }) => {
            if let Some(at) = text_click(app.modal_line, draft, col, row) {
                *cursor = at;
            }
        }
        Some(Modal::Finder { query, cursor, .. }) => {
            if let Some(at) = text_click(app.modal_line, query, col, row) {
                *cursor = at;
            }
        }
        Some(Modal::Palette { query, cursor, .. }) => {
            if let Some(at) = text_click(app.modal_line, query, col, row) {
                *cursor = at;
            }
        }
        Some(Modal::MoveTo { query, cursor, .. }) => {
            if let Some(at) = text_click(app.modal_line, query, col, row) {
                *cursor = at;
            }
        }
        _ => {}
    }
}

fn place_hex_click(app: &mut App, col: u16, row: u16) {
    let Some(editor) = app.theme_editor.as_mut() else {
        return;
    };
    let Some(at) = text_click(app.hex_line, &editor.hex_draft, col, row) else {
        return;
    };
    editor.place_hex_cursor(at);
}
