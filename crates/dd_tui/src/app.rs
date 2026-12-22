use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use dd_edit::{Action, Editor};
use dd_render::PreviewPalette;
use dd_vault_core::{
    link_health, open, FileHit, GitOpResult, GitStatus, Index, Jump, JumpList, Paths, Registry,
    ReindexReport, Vault,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::text::Text;
use ratatui::Terminal;

use crate::ai::AiState;
use crate::theme::{choose_header_copy, AppTheme, ThemeLoad};
use crate::toasts::{Toast, ToastLevel};
use crate::tree::TreeState;

pub const DOUBLE_CLICK_MS: u128 = 420;
/// Busy loader frame while git/AI is running.
pub const BUSY_POLL: Duration = Duration::from_millis(80);
/// Wake to drain watch/index channels without drawing.
pub const CHANNEL_POLL: Duration = Duration::from_millis(100);
/// Long wait when nothing is pending.
pub const REST_POLL: Duration = Duration::from_millis(1000);

pub(crate) fn finder_empty_label(has_index: bool, indexing: bool, failed: bool) -> &'static str {
    if !has_index {
        if indexing {
            "Indexing"
        } else {
            "Search unavailable"
        }
    } else if failed {
        "Search unavailable"
    } else {
        "No matches"
    }
}

/// Cached markdown preview. Rebuilt when the buffer, size, theme, or vault tree changes.
pub(crate) struct PreviewCache {
    pub rel: Option<String>,
    pub src: String,
    pub max_w: u16,
    pub max_rows: u16,
    pub max_diagram_rows: u16,
    pub pal: PreviewPalette,
    pub epoch: u64,
    pub text: Text<'static>,
    pub links: Vec<dd_render::PreviewLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Tree,
    Editor,
    Preview,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leader {
    #[default]
    None,
    Space,
    SpaceV,
    SpaceF,
    SpaceS,
    SpaceT,
    SpaceB,
    SpaceN,
    SpaceA,
}

/// A drawn text field. `prefix` is the number of columns before the editable text.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextLine {
    pub area: Rect,
    pub prefix: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    VaultPicker {
        selected: usize,
    },
    Prompt {
        kind: PromptKind,
        draft: String,
        cursor: usize,
    },
    Confirm {
        kind: ConfirmKind,
        message: String,
    },
    Finder {
        kind: FinderKind,
        query: String,
        cursor: usize,
        selected: usize,
        hits: Vec<FileHit>,
    },
    Notice {
        title: String,
        message: String,
    },
    /// Folder picker for Move to…. The tree stays where it was.
    MoveTo {
        from: PathBuf,
        query: String,
        cursor: usize,
        selected: usize,
        folders: Vec<PathBuf>,
    },
    Palette {
        query: String,
        cursor: usize,
        selected: usize,
        items: Vec<PaletteItem>,
    },
    LocalGraph {
        graph: crate::local_graph::LocalGraph,
        selected: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: &'static str,
    pub label: &'static str,
    pub keys: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinderKind {
    Files,
    Content,
    Tags,
    Wiki,
    Backlinks,
    Health,
    LinkMap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    New {
        parent: PathBuf,
    },
    Rename {
        rel: PathBuf,
    },
    GitCommit {
        then_push: bool,
    },
    AiProvider,
    AiKey {
        then_enable: bool,
    },
    AiModel,
    /// Path for a vault that does not exist in the app yet.
    VaultPath {
        create: bool,
    },
    /// Name for the untitled buffer.
    SaveAs,
    /// Name for a note that does not exist yet.
    NewNote,
    /// New file name when the destination already has this name.
    MoveRename {
        from: PathBuf,
        dest_dir: PathBuf,
    },
}

/// Why a confirm is about to create or save a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteSource {
    /// Write the untitled buffer.
    Draft,
    /// Create a heading and open it.
    New,
    /// Create today's daily note.
    Daily,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    Delete {
        rel: PathBuf,
    },
    Discard {
        next: DiscardNext,
    },
    ReloadDisk {
        rel: PathBuf,
    },
    AiSend,
    ForgetVault {
        name: String,
        path: String,
    },
    CreateNote {
        rel: PathBuf,
        heading: Option<String>,
    },
    /// Save and continue, discard, or cancel before leaving a modified note.
    Leave {
        next: LeaveNext,
    },
    /// The file on disk is a revision this editor has not acknowledged.
    DiskConflict {
        rel: PathBuf,
    },
    /// A finished AI reply no longer matches the note that requested it.
    AiReview,
    /// The write failed before replacing the file.
    SaveFailed {
        rel: PathBuf,
    },
    /// Create or open a vault at `path`. Nothing is written until this is accepted.
    MakeVault {
        path: PathBuf,
        create: bool,
    },
    /// Create or save `rel`. Nothing is written until this is accepted.
    PlaceNote {
        rel: PathBuf,
        source: NoteSource,
    },
    /// The link check is clean. Nothing is written until this is accepted.
    MoveReady {
        plan: dd_vault_core::MovePlan,
    },
    /// Old and new destinations, grouped by note.
    MoveReview {
        plan: dd_vault_core::MovePlan,
    },
    /// The destination name is taken. `y` does not replace it.
    MoveCollision {
        from: PathBuf,
        dest_dir: PathBuf,
    },
    /// Ambiguous or unreadable links. Nothing is written.
    MoveBlocked {
        plan: dd_vault_core::MovePlan,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaveNext {
    Quit,
    SwitchVault(String),
    ForgetVault { name: String, path: String },
    OpenOriginal { vault: String, note: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskSeen {
    pub rel: PathBuf,
    pub stamp: String,
}

pub(crate) fn leave_message(editor: &Editor) -> String {
    let name = editor.rel.as_deref().unwrap_or("This note");
    format!("{name} has unsaved changes.")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscardNext {
    Navigate(NavigateTo),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpAction {
    /// Push the current location onto the back stack (finder, gf, open).
    Record,
    /// Pop the back stack after a successful jump.
    Back,
    /// Pop the forward stack after a successful jump.
    Forward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigateTo {
    pub rel: PathBuf,
    pub heading: Option<String>,
    pub cursor: Option<usize>,
    pub scroll: Option<usize>,
    pub scroll_off: Option<usize>,
    pub jump: JumpAction,
}

impl NavigateTo {
    pub fn file(rel: PathBuf) -> Self {
        Self {
            rel,
            heading: None,
            cursor: None,
            scroll: None,
            scroll_off: None,
            jump: JumpAction::Record,
        }
    }

    pub fn from_jump(loc: Jump, action: JumpAction) -> Self {
        Self {
            rel: loc.rel,
            heading: None,
            cursor: Some(loc.cursor),
            scroll: Some(loc.scroll),
            scroll_off: Some(loc.scroll_off),
            jump: action,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseDrag {
    pub start_line: usize,
    pub start_col: usize,
    pub linewise: bool,
    pub moved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDrag {
    Tree,
    Preview,
}

pub struct App {
    pub theme: AppTheme,
    pub header_copy: String,
    pub vault: Option<Vault>,
    pub registry: Registry,
    pub paths: Option<Paths>,
    pub modal: Option<Modal>,
    pub leader: Leader,
    pub toasts: Vec<Toast>,
    pub should_quit: bool,
    pub show_help: bool,
    pub help_scroll: u16,
    pub help_scroll_max: u16,
    /// Draw should show the Help page of Settings once.
    pub settings_jump_help: bool,
    /// Draw should keep the highlighted settings row on screen once.
    pub settings_follow: bool,
    /// Left-hand section. 0 themes, 1 editor, 2 window, 3 ai, 4 keymap, 5 help.
    pub settings_nav: u8,
    /// Highlighted row on Editor, Window, AI, and Keymap.
    pub settings_row: usize,
    /// A prompt opened from Settings takes keys until it closes.
    pub settings_modal: bool,
    /// Last drawn section list. A zero-size rect is inactive.
    pub settings_nav_area: Rect,
    pub show_theme: bool,
    pub theme_picker: Option<ldnddev_theme::ThemePicker>,
    pub theme_editor: Option<ldnddev_theme::ThemeEditor>,
    pub omarchy_paths: ldnddev_theme::OmarchyPaths,
    pub follow_stamp: Option<String>,
    pub theme_status: Option<String>,
    pub pane: Pane,
    pub tree: TreeState,
    pub tree_area: Rect,
    pub tree_inner: Rect,
    pub editor_area: Rect,
    /// Last tree click: path, whether it hit the triangle, and when.
    pub last_click: Option<(PathBuf, bool, Instant)>,
    pub mouse_drag: Option<MouseDrag>,
    pub editor: Editor,
    pub editor_inner: Rect,
    /// Last drawn single-line fields. A zero-width area is inactive.
    pub modal_line: TextLine,
    pub cmd_line: TextLine,
    pub ai_line: TextLine,
    pub hex_line: TextLine,
    /// Soft-wrap the notes pane. Loaded from the vault `wrap` setting. Preview always wraps.
    pub wrap_notes: bool,
    pub preview_visible: bool,
    pub preview_scroll: u16,
    /// Full-body reading view of the rendered preview.
    pub preview_read: bool,
    /// Cursor row in `preview_lines` while reading.
    pub preview_row: usize,
    /// Visual-line anchor while selecting preview rows to copy.
    pub preview_visual: Option<usize>,
    /// Wrapped preview rows from the last reading-mode draw.
    pub preview_lines: Vec<String>,
    /// For each reading-mode row: rendered source line and char column.
    pub preview_origin: Vec<(usize, usize)>,
    pub preview_area: Rect,
    pub preview_inner: Rect,
    pub index: Option<Index>,
    pub index_rx: Option<mpsc::Receiver<Result<ReindexReport, String>>>,
    /// Shown when the finder has no rows: Indexing, No matches, or Search unavailable.
    pub finder_empty: &'static str,
    pub watch: Option<crate::watch::VaultWatch>,
    pub reindex_queued: bool,
    pub quiet_reindex: bool,
    /// Disk revision the open note last opened, saved, reloaded, or kept.
    pub disk_seen: Option<DiskSeen>,
    pub pending_disk_prompt: Option<PathBuf>,
    /// Notice opened from a conflict. Esc returns to that conflict.
    pub restore_modal: Option<Box<Modal>>,
    /// Leave action waiting on a name for an untitled draft.
    pub pending_leave: Option<LeaveNext>,
    /// Rows scrolled inside the active confirm dialog.
    pub modal_scroll: u16,
    pub(crate) modal_anchor: String,
    /// Preview pane was drawn on the last frame. Tab skips it when false.
    pub preview_room: bool,
    pub git: GitStatus,
    pub git_rx: Option<mpsc::Receiver<Result<(String, GitOpResult), String>>>,
    pub busy_kind: Option<&'static str>,
    pub ai: AiState,
    pub zen: bool,
    pub focus: bool,
    pub explore: bool,
    pub tree_split: u16,
    pub preview_split: u16,
    /// Widen the tree while it is focused. Saved with the vault.
    pub widen_tree: bool,
    /// A divider drag this visit. The overlay stays off until the pane or width changes.
    pub tree_hold: bool,
    /// Click targets for the Move to… folder list. Filled while that dialog is drawn.
    pub(crate) move_rows: Vec<(Rect, usize)>,
    /// The last move, so Undo move can put the file and the links back together.
    pub undo_move: Option<dd_vault_core::UndoMove>,
    pub split_drag: Option<SplitDrag>,
    pub body_width: u16,
    pub jumps: JumpList,
    pub(crate) preview_cache: Option<PreviewCache>,
    pub(crate) preview_epoch: u64,
    #[cfg(test)]
    pub preview_builds: u32,
}

impl App {
    pub fn from_load(load: ThemeLoad) -> Self {
        let mut app = Self::new(load.theme);
        app.theme_status = load.warning.clone();
        if let Some(msg) = load.warning {
            app.push_toast(ToastLevel::Warning, msg);
        }
        app
    }

    /// Re-read `omarchy: follow` when the desktop theme file changes.
    pub fn refresh_followed_theme(&mut self) -> bool {
        if self.show_theme {
            return false;
        }
        if !matches!(
            self.theme.omarchy,
            Some(ldnddev_theme::OmarchyChoice::Follow)
        ) {
            return false;
        }
        let stamp = ldnddev_theme::follow_stamp(&self.omarchy_paths);
        if stamp == self.follow_stamp {
            return false;
        }
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let load = crate::theme::AppTheme::load_resolved(
            &cwd,
            ldnddev_theme::default_config_home().as_deref(),
            &self.omarchy_paths,
        );
        self.follow_stamp = stamp;
        self.theme = load.theme;
        if let Some(msg) = load.warning {
            self.push_toast(ToastLevel::Warning, msg);
        }
        true
    }

    pub fn open_theme_ui(&mut self) {
        if self.show_theme {
            return;
        }
        self.show_help = false;
        self.show_theme = true;
        self.settings_jump_help = false;
        self.settings_follow = true;
        self.settings_nav = 0;
        self.settings_row = 0;
        self.settings_modal = false;
        self.help_scroll = 0;
        self.leader = Leader::None;
        let palette = crate::theme::palette_from_theme(&self.theme);
        let picker = ldnddev_theme::ThemePicker::new(
            palette.clone(),
            crate::theme::extra_theme_fields(),
            self.omarchy_paths.clone(),
        );
        if picker.lists_omarchy() {
            self.theme_picker = Some(picker);
            self.theme_editor = None;
        } else {
            self.theme_picker = None;
            self.theme_editor = Some(ldnddev_theme::ThemeEditor::new(
                palette,
                crate::theme::extra_theme_fields(),
            ));
        }
    }

    /// Open Settings on the Help page.
    /// An open color editor returns to the theme list when that list exists.
    pub fn show_settings_help(&mut self) {
        if !self.show_theme {
            self.open_theme_ui();
        } else if self.theme_picker.is_some() {
            let editor = self.theme_editor.take();
            if let Some(editor) = editor {
                if let Some(picker) = self.theme_picker.as_mut() {
                    picker.palette = editor.palette.clone();
                    picker.save_target = editor.save_target;
                }
                crate::theme::apply_palette(&mut self.theme, &editor.palette);
            }
        }
        self.settings_nav = crate::settings::HELP;
        self.settings_row = 0;
        self.help_scroll = 0;
        self.settings_jump_help = true;
        self.settings_follow = false;
        self.show_help = false;
    }

    pub fn new(theme: AppTheme) -> Self {
        let header_copy = choose_header_copy(&theme.header_quotes);
        let omarchy_paths = ldnddev_theme::OmarchyPaths::system();
        let follow_stamp = match &theme.omarchy {
            Some(ldnddev_theme::OmarchyChoice::Follow) => {
                ldnddev_theme::follow_stamp(&omarchy_paths)
            }
            _ => None,
        };
        Self {
            theme,
            header_copy,
            vault: None,
            registry: Registry::default(),
            paths: None,
            modal: None,
            leader: Leader::None,
            toasts: Vec::new(),
            should_quit: false,
            show_help: false,
            help_scroll: 0,
            help_scroll_max: 0,
            settings_jump_help: false,
            settings_follow: false,
            settings_nav: 0,
            settings_row: 0,
            settings_modal: false,
            settings_nav_area: Rect::default(),
            show_theme: false,
            theme_picker: None,
            theme_editor: None,
            omarchy_paths,
            follow_stamp,
            theme_status: None,
            pane: Pane::Tree,
            tree: TreeState::default(),
            tree_area: Rect::default(),
            tree_inner: Rect::default(),
            editor_area: Rect::default(),
            last_click: None,
            mouse_drag: None,
            editor: Editor::empty(),
            editor_inner: Rect::default(),
            modal_line: TextLine::default(),
            cmd_line: TextLine::default(),
            ai_line: TextLine::default(),
            hex_line: TextLine::default(),
            wrap_notes: true,
            preview_visible: true,
            preview_scroll: 0,
            preview_read: false,
            preview_row: 0,
            preview_visual: None,
            preview_lines: Vec::new(),
            preview_origin: Vec::new(),
            preview_area: Rect::default(),
            preview_inner: Rect::default(),
            index: None,
            index_rx: None,
            finder_empty: "No matches",
            watch: None,
            reindex_queued: false,
            quiet_reindex: false,
            disk_seen: None,
            pending_disk_prompt: None,
            restore_modal: None,
            pending_leave: None,
            modal_scroll: 0,
            modal_anchor: String::new(),
            preview_room: true,
            git: GitStatus::default(),
            git_rx: None,
            busy_kind: None,
            ai: AiState::default(),
            zen: false,
            focus: false,
            explore: false,
            tree_split: 0,
            preview_split: 0,
            widen_tree: true,
            tree_hold: false,
            move_rows: Vec::new(),
            undo_move: None,
            split_drag: None,
            body_width: 120,
            jumps: JumpList::default(),
            preview_cache: None,
            preview_epoch: 0,
            #[cfg(test)]
            preview_builds: 0,
        }
    }

    pub fn attach_registry(&mut self) {
        match Paths::from_env() {
            Ok(paths) => {
                match Registry::load(&paths) {
                    Ok(reg) => self.registry = reg,
                    Err(err) => self.push_toast(ToastLevel::Warning, err.to_string()),
                }
                self.paths = Some(paths);
                self.load_ai_settings();
            }
            Err(err) => self.push_toast(ToastLevel::Warning, err.to_string()),
        }
    }

    pub fn apply_initial_vault(&mut self, initial: Option<Vault>) {
        if let Some(vault) = initial {
            self.set_open_vault(vault);
            return;
        }
        if let Some(path) = self.registry.last_path() {
            match open(&path) {
                Ok(vault) => {
                    self.set_open_vault(vault);
                    return;
                }
                Err(err) => {
                    self.push_toast(
                        ToastLevel::Warning,
                        format!("Last vault unavailable: {err}"),
                    );
                }
            }
        }
        self.open_picker();
    }

    pub fn set_open_vault(&mut self, vault: Vault) {
        if self.vault.is_some() {
            self.save_session();
        }
        self.jumps.clear();
        let cfg = dd_vault_core::VaultConfig::load(&vault.meta_dir);
        self.wrap_notes = cfg.wrap;
        self.preview_visible = cfg.preview;
        self.zen = false;
        self.focus = false;
        self.explore = false;
        self.preview_read = false;
        self.preview_visual = None;
        self.preview_row = 0;
        self.preview_lines.clear();
        self.tree_split = 0;
        self.preview_split = 0;
        self.widen_tree = true;
        self.tree_hold = false;
        self.undo_move = None;
        self.preview_scroll = 0;
        self.registry.register(&vault);
        self.persist_registry();
        self.tree = TreeState::load(&vault);
        self.editor = Editor::empty();
        match Index::open(&vault.meta_dir) {
            Ok(idx) => self.index = Some(idx),
            Err(err) => {
                self.index = None;
                self.push_toast(ToastLevel::Warning, format!("Index: {err}"));
            }
        }
        self.reindex_queued = false;
        self.quiet_reindex = false;
        self.disk_seen = None;
        self.pending_disk_prompt = None;
        self.restore_modal = None;
        self.pending_leave = None;
        self.preview_cache = None;
        self.preview_epoch = self.preview_epoch.wrapping_add(1);
        self.vault = Some(vault);
        self.refresh_git();
        self.spawn_reindex();
        if let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) {
            self.start_watch(&root);
        }
        self.modal = None;
        self.leader = Leader::None;
        self.restore_session();
        if let Some(v) = &self.vault {
            self.push_toast(ToastLevel::Success, format!("Opened vault: {}", v.name));
        }
    }

    pub fn persist_registry(&mut self) {
        if let Some(paths) = &self.paths {
            if let Err(err) = self.registry.save(paths) {
                self.push_toast(
                    ToastLevel::Warning,
                    format!("Could not save vaults.toml: {err}"),
                );
            }
        }
    }

    pub fn open_picker(&mut self) {
        let selected = if self.registry.vaults.is_empty() {
            0
        } else {
            self.registry
                .last_path()
                .and_then(|p| {
                    let s = p.to_string_lossy();
                    self.registry.vaults.iter().position(|e| e.path == s)
                })
                .unwrap_or(0)
        };
        self.modal = Some(Modal::VaultPicker { selected });
        self.leader = Leader::None;
    }

    pub fn begin_forget_vault(&mut self) {
        let Some(Modal::VaultPicker { selected }) = self.modal else {
            return;
        };
        let Some(entry) = self.registry.vaults.get(selected).cloned() else {
            return;
        };
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::ForgetVault {
                name: entry.name.clone(),
                path: entry.path.clone(),
            },
            message: format!(
                "Remove vault '{}' from the list?\n{}\n\nThe folder on disk is not deleted.",
                entry.name, entry.path
            ),
        });
    }

    pub fn forget_vault(&mut self, path: &str, name: &str) {
        let was_open = self
            .vault
            .as_ref()
            .is_some_and(|v| v.root.to_string_lossy() == path);
        if !self.registry.unregister(path) {
            self.modal = None;
            return;
        }
        self.persist_registry();
        if was_open {
            self.close_vault();
        }
        self.push_toast(
            ToastLevel::Success,
            format!("Removed '{name}' from the list (files kept)"),
        );
        self.open_picker();
    }

    pub fn close_vault(&mut self) {
        self.save_session();
        self.jumps.clear();
        self.watch = None;
        self.index_rx = None;
        self.index = None;
        self.vault = None;
        self.tree = TreeState::default();
        self.editor = Editor::empty();
        self.git = GitStatus::default();
        self.git_rx = None;
        self.busy_kind = None;
        self.preview_scroll = 0;
        self.preview_cache = None;
        self.preview_epoch = self.preview_epoch.wrapping_add(1);
        self.disk_seen = None;
        self.restore_modal = None;
        self.pending_leave = None;
    }

    pub fn activate_picker_selection(&mut self) {
        let Some(Modal::VaultPicker { selected }) = self.modal else {
            return;
        };
        if self.registry.vaults.is_empty() {
            self.begin_vault_path(selected == 0);
            return;
        }
        let Some(entry) = self.registry.vaults.get(selected).cloned() else {
            return;
        };
        if self
            .vault
            .as_ref()
            .is_some_and(|vault| vault.root.to_string_lossy() == entry.path)
        {
            self.modal = None;
            return;
        }
        if self.editor.dirty {
            self.modal = Some(Modal::Confirm {
                kind: ConfirmKind::Leave {
                    next: LeaveNext::SwitchVault(entry.path),
                },
                message: leave_message(&self.editor),
            });
            return;
        }
        self.open_registered(&entry.path);
    }

    pub fn open_registered(&mut self, path: &str) {
        match open(std::path::Path::new(path)) {
            Ok(vault) => self.set_open_vault(vault),
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    pub fn push_toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        crate::toasts::push_toast(&mut self.toasts, level, message);
    }

    /// Rows of the notes pane that show buffer text (the command line takes the last row).
    pub fn editor_text_rows(&self) -> usize {
        let h = self.editor_inner.height as usize;
        if h == 0 {
            return 0;
        }
        if matches!(
            self.editor.mode,
            dd_edit::Mode::Command | dd_edit::Mode::Search
        ) {
            h.saturating_sub(1)
        } else {
            h
        }
    }

    /// Columns available for note text. `usize::MAX` means do not wrap.
    ///
    /// One column stays clear on the right so glyphs do not sit under the scrollbar,
    /// matching the preview pane.
    pub fn editor_wrap_width(&self) -> usize {
        if !self.wrap_notes {
            return usize::MAX;
        }
        let gutter = self.editor.gutter_cols();
        const RIGHT_PAD: u16 = 1;
        (self
            .editor_inner
            .width
            .saturating_sub(gutter)
            .saturating_sub(RIGHT_PAD) as usize)
            .max(1)
    }

    #[cfg(test)]
    pub fn editor_title(&self) -> String {
        self.editor_title_in(usize::MAX)
    }

    /// Keep the mode and the unsaved mark. Shorten only the note name.
    pub fn editor_title_in(&self, width: usize) -> String {
        let drafting = self.editor.rel.is_none()
            && (self.editor.dirty
                || !self.editor.text().is_empty()
                || !matches!(self.editor.mode, dd_edit::Mode::Normal));
        let name = if let Some(rel) = self.editor.rel.as_deref() {
            rel.to_string()
        } else if drafting {
            "Untitled".to_string()
        } else {
            "(no note)".to_string()
        };
        let dirty = if self.editor.dirty { " ±" } else { "" };
        let mode = self.editor.mode.label();
        let suffix = match self.git.state.title_badge_owned() {
            Some(badge) => format!(" — {mode}{dirty}  {badge} "),
            None => format!(" — {mode}{dirty} "),
        };
        let name_cols = width.saturating_sub(suffix.chars().count() + 1);
        let shown = if name_cols == 0 {
            String::new()
        } else {
            dd_vault_core::middle_ellipsis(&name, name_cols)
        };
        format!(" {shown}{suffix}")
    }

    pub fn load_note(&mut self, rel: PathBuf) {
        let Some(vault) = &self.vault else {
            return;
        };
        let abs = match dd_vault_core::confined_path(&vault.root, &rel) {
            Ok(path) => path,
            Err(err) => {
                self.push_toast(ToastLevel::Error, err.to_string());
                return;
            }
        };
        if !abs.is_file() {
            self.push_toast(ToastLevel::Error, format!("not a file: {}", rel.display()));
            return;
        }
        match Editor::open(abs, rel.to_string_lossy().into_owned()) {
            Ok(ed) => {
                self.editor = ed;
                self.remember_disk(&rel);
                if self.preview_read {
                    self.preview_scroll = 0;
                    self.preview_row = 0;
                    self.preview_visual = None;
                } else {
                    self.pane = Pane::Editor;
                }
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    pub fn save_note(&mut self) -> bool {
        let Some(vault) = &self.vault else {
            self.push_toast(ToastLevel::Error, "No vault open");
            return false;
        };
        let Some(rel) = self.editor.rel.clone() else {
            self.begin_save_draft();
            return false;
        };
        let root = vault.root.clone();
        let rel_path = PathBuf::from(&rel);
        if self.disk_conflicts(&root, &rel_path) {
            self.modal = Some(Modal::Confirm {
                kind: ConfirmKind::DiskConflict {
                    rel: rel_path.clone(),
                },
                message: format!(
                    "{rel} changed on disk since you last saw it.\nYour unsaved edits are still here."
                ),
            });
            return false;
        }
        let text = self.editor.text();
        match dd_vault_core::write_vault_file(&root, &rel_path, text.as_bytes()) {
            Ok(path) => {
                self.editor.path = Some(path);
                self.editor.mark_saved();
                self.disk_seen = Some(DiskSeen {
                    rel: rel_path,
                    stamp: dd_vault_core::content_stamp(text.as_bytes()),
                });
                self.push_toast(ToastLevel::Success, format!("Saved {rel}"));
                self.refresh_git();
                if matches!(
                    self.modal,
                    Some(Modal::Confirm {
                        kind: ConfirmKind::SaveFailed { .. },
                        ..
                    })
                ) {
                    self.modal = self.restore_modal.take().map(|modal| *modal);
                }
                true
            }
            Err(err) => {
                self.show_save_failed(rel_path, &err.to_string());
                false
            }
        }
    }

    fn show_save_failed(&mut self, rel: PathBuf, err: &str) {
        let already = matches!(
            self.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::SaveFailed { .. },
                ..
            })
        );
        if !already {
            self.restore_modal = self.modal.take().map(Box::new);
        }
        let name = rel.display().to_string();
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::SaveFailed { rel },
            message: format!(
                "Save failed: {err}\n{name} on disk was not changed.\nYour draft is still here."
            ),
        });
    }

    pub(crate) fn remap_open_paths(&mut self, from: &Path, to: &Path) {
        if let Some(rel) = self.editor.rel.clone() {
            if let Some(next) = dd_vault_core::remap_moved_path(Path::new(&rel), from, to) {
                if let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) {
                    if let Ok(abs) = dd_vault_core::confined_path(&root, &next) {
                        self.editor.path = Some(abs);
                    }
                }
                self.editor.rel = Some(next.to_string_lossy().into_owned());
            }
        }
        if let Some(seen) = self.disk_seen.as_mut() {
            if let Some(next) = dd_vault_core::remap_moved_path(&seen.rel, from, to) {
                seen.rel = next;
            }
        }
        self.jumps.map_rels(|rel| {
            if let Some(next) = dd_vault_core::remap_moved_path(rel, from, to) {
                *rel = next;
            }
        });
        if let Some(open_rel) = self.tree.open_rel.clone() {
            if let Some(next) = dd_vault_core::remap_moved_path(&open_rel, from, to) {
                self.tree.open_rel = Some(next);
            }
        }
    }

    fn disk_conflicts(&self, root: &Path, rel: &Path) -> bool {
        use dd_vault_core::DiskSave;
        let seen = self
            .disk_seen
            .as_ref()
            .filter(|seen| seen.rel == rel)
            .map(|seen| seen.stamp.as_str());
        match dd_vault_core::read_vault_bytes(root, rel, 2_000_000) {
            Ok(bytes) => {
                dd_vault_core::classify_disk_save(&self.editor.text(), Some(&bytes), seen)
                    == DiskSave::Conflict
            }
            Err(err) if dd_vault_core::is_missing(&err) => false,
            Err(_) => true,
        }
    }

    pub fn remember_disk(&mut self, rel: &Path) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            self.disk_seen = None;
            return;
        };
        let stamp = match dd_vault_core::read_vault_bytes(&root, rel, 2_000_000) {
            Ok(bytes) => dd_vault_core::content_stamp(&bytes),
            Err(err) if dd_vault_core::is_missing(&err) => String::new(),
            Err(_) => "unreadable".into(),
        };
        self.disk_seen = Some(DiskSeen {
            rel: rel.to_path_buf(),
            stamp,
        });
    }

    pub fn request_quit(&mut self, force: bool) {
        self.save_session();
        if force || !self.editor.dirty {
            self.should_quit = true;
            return;
        }
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::Leave {
                next: LeaveNext::Quit,
            },
            message: leave_message(&self.editor),
        });
    }

    pub fn leave_save(&mut self) {
        let Some(next) = self.take_leave() else {
            return;
        };
        if self.editor.rel.is_none() {
            self.pending_leave = Some(next);
            self.begin_save_draft();
            return;
        }
        if !self.save_note() {
            return;
        }
        self.finish_leave(next);
    }

    pub fn leave_discard(&mut self) {
        let Some(next) = self.take_leave() else {
            return;
        };
        match &next {
            LeaveNext::Quit => {
                self.editor.dirty = false;
                self.modal = None;
                self.should_quit = true;
            }
            LeaveNext::SwitchVault(path) => {
                let path = path.clone();
                match open(std::path::Path::new(&path)) {
                    Ok(vault) => {
                        self.modal = None;
                        self.set_open_vault(vault);
                    }
                    Err(err) => {
                        self.modal = Some(Modal::Confirm {
                            kind: ConfirmKind::Leave { next },
                            message: leave_message(&self.editor),
                        });
                        self.push_toast(ToastLevel::Error, err.to_string());
                    }
                }
            }
            LeaveNext::ForgetVault { name, path } => {
                let name = name.clone();
                let path = path.clone();
                self.editor.dirty = false;
                self.modal = None;
                self.forget_vault(&path, &name);
            }
            LeaveNext::OpenOriginal { vault, note } => {
                let vault = vault.clone();
                let note = note.clone();
                self.editor.dirty = false;
                self.modal = None;
                self.finish_open_original(&vault, &note);
            }
        }
    }

    pub fn leave_cancel(&mut self) {
        let review = matches!(
            self.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::Leave {
                    next: LeaveNext::OpenOriginal { .. },
                },
                ..
            })
        );
        self.modal = None;
        if review && self.ai.held.is_some() {
            self.show_ai_review();
        }
    }

    fn take_leave(&mut self) -> Option<LeaveNext> {
        match self.modal.clone() {
            Some(Modal::Confirm {
                kind: ConfirmKind::Leave { next },
                ..
            }) => Some(next),
            _ => None,
        }
    }

    pub(crate) fn finish_leave(&mut self, next: LeaveNext) {
        match next {
            LeaveNext::Quit => {
                self.modal = None;
                self.should_quit = true;
            }
            LeaveNext::SwitchVault(path) => {
                self.modal = None;
                self.open_registered(&path);
            }
            LeaveNext::ForgetVault { name, path } => {
                self.modal = None;
                self.forget_vault(&path, &name);
            }
            LeaveNext::OpenOriginal { vault, note } => {
                self.modal = None;
                self.finish_open_original(&vault, &note);
            }
        }
    }

    fn finish_open_original(&mut self, vault: &str, note: &str) {
        let same = self
            .vault
            .as_ref()
            .is_some_and(|open| open.root.to_string_lossy() == vault);
        if !same {
            self.open_registered(vault);
        }
        if self
            .vault
            .as_ref()
            .is_some_and(|open| open.root.to_string_lossy() == vault)
            && self.editor.rel.as_deref() != Some(note)
        {
            self.load_note(PathBuf::from(note));
        }
        if self.ai.held.is_some() {
            self.show_ai_review();
        }
    }

    pub fn show_ai_review(&mut self) {
        let Some(held) = &self.ai.held else {
            return;
        };
        let note = held
            .anchor
            .note
            .as_deref()
            .unwrap_or("the note that requested it");
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::AiReview,
            message: format!(
                "The AI reply for {note} arrived after that note changed.\nIt was not inserted."
            ),
        });
    }

    pub fn compare_disk(&mut self, rel: &Path) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            return;
        };
        let disk = dd_vault_core::read_vault_text(&root, rel, 2_000_000)
            .unwrap_or_else(|_| "(file is gone)".into());
        let diff = dd_vault_core::brief_diff(&self.editor.text(), &disk, 40);
        self.restore_modal = Some(Box::new(Modal::Confirm {
            kind: ConfirmKind::DiskConflict {
                rel: rel.to_path_buf(),
            },
            message: format!(
                "{} changed on disk since you last saw it.\nYour unsaved edits are still here.",
                rel.display()
            ),
        }));
        self.modal = Some(Modal::Notice {
            title: format!("Compare {}", rel.display()),
            message: diff,
        });
    }

    pub fn save_conflict_copy(&mut self, rel: &Path) {
        let Some(root) = self.vault.as_ref().map(|vault| vault.root.clone()) else {
            return;
        };
        let text = self.editor.text();
        for n in 1..100 {
            let dest = dd_vault_core::copy_sibling(rel, n);
            let occupied = dd_vault_core::confined_path(&root, &dest)
                .ok()
                .is_some_and(|path| path.exists());
            if occupied {
                continue;
            }
            match dd_vault_core::write_vault_file(&root, &dest, text.as_bytes()) {
                Ok(_) => {
                    self.modal = self.restore_modal.take().map(|modal| *modal);
                    self.push_toast(
                        ToastLevel::Success,
                        format!("Saved a copy at {}", dest.display()),
                    );
                    self.refresh_git();
                }
                Err(err) => self.push_toast(ToastLevel::Error, format!("Save failed: {err}")),
            }
            return;
        }
        self.push_toast(ToastLevel::Error, "Save failed: no free copy name");
    }

    pub fn open_ai_original(&mut self) {
        let Some(held) = self.ai.held.clone() else {
            return;
        };
        let Some(note) = held.anchor.note.clone() else {
            self.push_toast(ToastLevel::Info, "That reply was not tied to a note");
            return;
        };
        let vault = held.anchor.vault.to_string_lossy().into_owned();
        let same_vault = self
            .vault
            .as_ref()
            .is_some_and(|open| open.root.to_string_lossy() == vault);
        let same_note = same_vault && self.editor.rel.as_deref() == Some(note.as_str());
        if same_note {
            self.push_toast(ToastLevel::Info, "This is the original note");
            return;
        }
        if self.editor.dirty {
            self.modal = Some(Modal::Confirm {
                kind: ConfirmKind::Leave {
                    next: LeaveNext::OpenOriginal { vault, note },
                },
                message: leave_message(&self.editor),
            });
            return;
        }
        self.modal = None;
        self.finish_open_original(&vault, &note);
    }

    pub fn copy_held_ai(&mut self) {
        let Some(text) = self.ai.held.as_ref().map(|held| held.text.clone()) else {
            return;
        };
        self.copy_text_to_clipboard(&text);
        self.push_toast(ToastLevel::Info, "Copied the AI reply");
    }

    pub fn dismiss_held_ai(&mut self) {
        self.ai.held = None;
        self.modal = None;
    }

    pub fn open_file(&mut self, rel: PathBuf) {
        self.navigate(NavigateTo::file(rel));
    }

    pub fn apply_editor_action(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Save => {
                self.save_note();
            }
            Action::Quit => self.request_quit(false),
            Action::QuitForce => self.request_quit(true),
            Action::SaveQuit => {
                self.save_note();
                if !self.editor.dirty {
                    self.save_session();
                    self.should_quit = true;
                }
            }
            Action::Open(name) => {
                let rel = std::path::PathBuf::from(name);
                self.open_file(rel);
            }
            Action::Help => self.show_settings_help(),
            Action::Error(msg) => self.push_toast(ToastLevel::Error, msg),
            Action::Info(msg) => self.push_toast(ToastLevel::Info, msg),
            Action::WikiPicker => self.open_finder(FinderKind::Wiki),
            Action::Git(op) => self.handle_git(op),
            Action::Daily => self.open_daily(),
            Action::AiToggle => self.cycle_ai_card(),
            Action::AiOn => self.ai_enable(),
            Action::AiOff => self.ai_disable(),
            Action::AiPrompt(p) => self.request_ai(p, None),
            Action::AiProvider(name) => {
                if name.trim().is_empty() {
                    self.prompt_ai_provider();
                } else {
                    self.set_ai_provider(&name);
                }
            }
            Action::AiKey(key) => match key {
                Some(k) => self.submit_ai_key(k, false),
                None => self.prompt_ai_key(false),
            },
            Action::AiModel(model) => match model {
                Some(m) => self.submit_ai_model(m),
                None => self.prompt_ai_model(),
            },
            Action::CopyClipboard(text) => self.copy_text_to_clipboard(&text),
            Action::FollowLink { from_gf } => self.follow_link(from_gf),
            Action::OpenExternal => self.open_external_at_caret(),
        }
    }

    pub fn poll_index(&mut self) -> bool {
        let recv = self.index_rx.as_ref().map(mpsc::Receiver::try_recv);
        match recv {
            Some(Ok(Ok(report))) => {
                let noisy = !self.quiet_reindex;
                if noisy {
                    self.push_toast(
                        ToastLevel::Success,
                        format!("Indexed {} notes", report.notes_indexed),
                    );
                }
                if let Some(v) = &self.vault {
                    self.index = Index::open(&v.meta_dir).ok();
                }
                self.index_rx = None;
                if matches!(self.modal, Some(Modal::Finder { .. })) {
                    self.refresh_finder();
                }
                if self.reindex_queued {
                    self.reindex_queued = false;
                    self.quiet_reindex = true;
                    self.spawn_reindex();
                }
                noisy || matches!(self.modal, Some(Modal::Finder { .. }))
            }
            Some(Ok(Err(err))) => {
                let noisy = !self.quiet_reindex;
                if noisy {
                    self.push_toast(ToastLevel::Error, format!("Reindex failed: {err}"));
                }
                self.index_rx = None;
                if matches!(self.modal, Some(Modal::Finder { .. })) {
                    self.refresh_finder();
                }
                noisy
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.index_rx = None;
                if matches!(self.modal, Some(Modal::Finder { .. })) {
                    self.refresh_finder();
                }
                false
            }
            _ => false,
        }
    }

    /// How long to wait for the next crossterm event before polling channels again.
    pub fn poll_timeout(&self) -> Duration {
        let mut wait = REST_POLL;
        if self.is_busy() {
            wait = BUSY_POLL;
        }
        if self.index_rx.is_some() || self.watch.is_some() {
            wait = wait.min(CHANNEL_POLL);
        }
        if let Some(deadline) = self.watch.as_ref().and_then(|w| w.next_deadline()) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            wait = wait.min(remaining.max(Duration::from_millis(1)));
        }
        if let Some(until) = crate::toasts::next_expiry(&self.toasts) {
            wait = wait.min(until.max(Duration::from_millis(1)));
        }
        wait
    }

    pub fn open_local_graph(&mut self) {
        self.leader = Leader::None;
        let Some(rel) = self.editor.rel.clone() else {
            self.push_toast(
                crate::toasts::ToastLevel::Info,
                "Open a note to see its link graph",
            );
            return;
        };
        let Some(idx) = self.index.as_ref() else {
            self.push_toast(crate::toasts::ToastLevel::Info, "Index is not ready");
            return;
        };
        match build_local_graph(idx, &rel) {
            Ok(graph) => {
                self.modal = Some(Modal::LocalGraph { graph, selected: 0 });
            }
            Err(err) => self.push_toast(crate::toasts::ToastLevel::Error, err.to_string()),
        }
    }

    pub fn open_finder(&mut self, kind: FinderKind) {
        self.leader = Leader::None;
        let hits = self.finder_hits(kind, "");
        self.modal = Some(Modal::Finder {
            kind,
            query: String::new(),
            cursor: 0,
            selected: 0,
            hits,
        });
    }

    pub fn finder_hits(&mut self, kind: FinderKind, query: &str) -> Vec<FileHit> {
        if kind == FinderKind::Backlinks {
            return self.backlink_hits(query);
        }
        if kind == FinderKind::Health {
            return self.health_hits();
        }
        if kind == FinderKind::LinkMap {
            return self.link_map_hits();
        }
        let indexing = self.index_rx.is_some();
        let found = self.index.as_ref().map(|idx| match kind {
            FinderKind::Files => idx.search_files(query),
            FinderKind::Content => idx.search_content(query),
            FinderKind::Tags => idx.search_tags(query),
            FinderKind::Wiki => idx.search_wiki(query),
            FinderKind::Backlinks | FinderKind::Health | FinderKind::LinkMap => Ok(Vec::new()),
        });
        let (label, hits) = match found {
            None => (finder_empty_label(false, indexing, false), Vec::new()),
            Some(Ok(hits)) => (finder_empty_label(true, indexing, false), hits),
            Some(Err(_)) => (finder_empty_label(true, indexing, true), Vec::new()),
        };
        self.finder_empty = label;
        hits
    }

    fn health_hits(&mut self) -> Vec<FileHit> {
        let Some(vault) = self.vault.clone() else {
            self.finder_empty = "No vault open";
            return Vec::new();
        };
        let report = match link_health(&vault.root) {
            Ok(report) => report,
            Err(_) => {
                self.finder_empty = "Link health failed";
                return Vec::new();
            }
        };
        let mut hits = Vec::new();
        for item in report.unresolved {
            hits.push(FileHit {
                path: item.path,
                title: "unresolved".into(),
                snippet: Some(format!("line {} · {}", item.line, item.shown)),
                heading: None,
                at: None,
            });
        }
        for item in report.ambiguous {
            hits.push(FileHit {
                path: item.path,
                title: "ambiguous".into(),
                snippet: Some(format!("line {} · {}", item.line, item.shown)),
                heading: None,
                at: None,
            });
        }
        for item in report.orphans {
            hits.push(FileHit {
                path: item.path.clone(),
                title: "orphan".into(),
                snippet: Some(item.path),
                heading: None,
                at: None,
            });
        }
        self.finder_empty = if hits.is_empty() {
            "No link issues"
        } else {
            "No matches"
        };
        hits
    }

    fn link_map_hits(&mut self) -> Vec<FileHit> {
        let Some(rel) = self.editor.rel.clone() else {
            self.finder_empty = "Open a note to see its link map";
            return Vec::new();
        };
        let Some(idx) = self.index.as_ref() else {
            self.finder_empty = finder_empty_label(false, self.index_rx.is_some(), false);
            return Vec::new();
        };
        match idx.link_map(&rel) {
            Ok(rows) => {
                self.finder_empty = "No links";
                rows.into_iter()
                    .map(|row| FileHit {
                        path: row.path,
                        title: row.label,
                        snippet: None,
                        heading: None,
                        at: None,
                    })
                    .collect()
            }
            Err(_) => {
                self.finder_empty = finder_empty_label(true, false, true);
                Vec::new()
            }
        }
    }

    fn backlink_hits(&mut self, query: &str) -> Vec<FileHit> {
        let Some(rel) = self.editor.rel.clone() else {
            self.finder_empty = "Open a note to see backlinks";
            return Vec::new();
        };
        let Some(idx) = self.index.as_ref() else {
            self.finder_empty = finder_empty_label(false, self.index_rx.is_some(), false);
            return Vec::new();
        };
        match idx.backlink_hits(&rel, query) {
            Ok(hits) if hits.is_empty() && query.trim().is_empty() => {
                self.finder_empty = "No backlinks";
                hits
            }
            Ok(hits) if hits.is_empty() => {
                self.finder_empty = "No matches";
                hits
            }
            Ok(hits) => {
                self.finder_empty = "No matches";
                hits
            }
            Err(_) => {
                self.finder_empty = finder_empty_label(true, false, true);
                Vec::new()
            }
        }
    }

    pub fn refresh_finder(&mut self) {
        let Some(Modal::Finder { kind, query, .. }) = &self.modal else {
            return;
        };
        let kind = *kind;
        let query = query.clone();
        let hits = self.finder_hits(kind, &query);
        if let Some(Modal::Finder {
            selected,
            hits: slot,
            ..
        }) = &mut self.modal
        {
            *slot = hits;
            *selected = (*selected).min(slot.len().saturating_sub(1));
        }
    }

    pub fn activate_finder(&mut self) {
        let Some(Modal::Finder {
            kind,
            selected,
            hits,
            ..
        }) = &self.modal
        else {
            return;
        };
        let Some(hit) = hits.get(*selected).cloned() else {
            return;
        };
        if hit.path.is_empty() {
            return;
        }
        let wiki = *kind == FinderKind::Wiki && self.editor.mode == dd_edit::Mode::Insert;
        self.modal = None;
        if wiki {
            let stem = std::path::Path::new(&hit.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&hit.title);
            let insert = match &hit.heading {
                Some(h) => format!("{stem}#{h}]]"),
                None => format!("{stem}]]"),
            };
            self.editor.insert_text(&insert);
        } else {
            self.navigate(NavigateTo {
                rel: PathBuf::from(hit.path),
                heading: hit.heading,
                cursor: hit.at,
                scroll: None,
                scroll_off: None,
                jump: JumpAction::Record,
            });
        }
    }

    pub fn toggle_preview(&mut self) {
        if self.preview_read {
            self.preview_read = false;
            self.preview_visual = None;
        }
        self.preview_visible = !self.preview_visible;
        if !self.preview_visible && self.pane == Pane::Preview {
            self.pane = Pane::Editor;
        }
        self.leader = Leader::None;
        self.save_session();
    }

    /// `<Space>P`: preview fills the body. Esc or `<Space>P` restores the split.
    pub fn toggle_preview_read(&mut self) {
        self.leader = Leader::None;
        if self.editor.rel.is_none() {
            self.push_toast(ToastLevel::Info, "Open a note to read the preview");
            return;
        }
        self.preview_read = !self.preview_read;
        self.preview_visual = None;
        if self.preview_read {
            self.preview_visible = true;
            self.pane = Pane::Preview;
            self.preview_row = self.preview_scroll as usize;
        } else if self.pane == Pane::Preview {
            self.pane = Pane::Editor;
        }
    }

    pub fn move_preview_by(&mut self, delta: isize) {
        let n = self.preview_lines.len().max(1);
        let cur = self.preview_row.min(n - 1) as isize;
        let next = (cur + delta).clamp(0, (n as isize) - 1) as usize;
        self.preview_row = next;
        self.reveal_preview_cursor();
    }

    pub fn reveal_preview_cursor(&mut self) {
        let view = self.preview_inner.height as usize;
        if view == 0 {
            return;
        }
        let n = self.preview_lines.len().max(1);
        let row = self.preview_row.min(n - 1);
        self.preview_row = row;
        let scroll = self.preview_scroll as usize;
        if row < scroll {
            self.preview_scroll = row as u16;
        } else if row >= scroll + view {
            self.preview_scroll = row.saturating_add(1).saturating_sub(view) as u16;
        }
    }

    /// Rendered rows covered by the preview cursor, or the visual selection.
    pub fn preview_yank_text(&self) -> String {
        if self.preview_lines.is_empty() {
            return String::new();
        }
        let last = self.preview_lines.len() - 1;
        let row = self.preview_row.min(last);
        let (start, end) = match self.preview_visual {
            Some(anchor) => {
                let anchor = anchor.min(last);
                (anchor.min(row), anchor.max(row))
            }
            None => (row, row),
        };
        self.preview_lines[start..=end].join("\n")
    }

    pub fn yank_preview(&mut self) {
        let text = self.preview_yank_text();
        if text.is_empty() {
            return;
        }
        let lines = text.lines().count();
        self.copy_text_to_clipboard(&text);
        self.preview_visual = None;
        self.push_toast(
            ToastLevel::Info,
            format!(
                "Copied {lines} preview line{}",
                if lines == 1 { "" } else { "s" }
            ),
        );
    }

    pub fn cycle_pane(&mut self) {
        let preview = self.preview_room && self.preview_layout_visible();
        self.pane = match self.pane {
            Pane::Tree => Pane::Editor,
            Pane::Editor if preview => Pane::Preview,
            Pane::Editor => {
                if self.tree_layout_visible() {
                    Pane::Tree
                } else {
                    Pane::Editor
                }
            }
            Pane::Preview => {
                if self.tree_layout_visible() {
                    Pane::Tree
                } else {
                    Pane::Editor
                }
            }
        };
    }

    pub fn tree_layout_visible(&self) -> bool {
        if self.preview_read || self.zen {
            return false;
        }
        if self.explore {
            return true;
        }
        if self.focus {
            return false;
        }
        self.body_width >= 80
    }

    pub fn preview_layout_visible(&self) -> bool {
        if self.preview_read {
            return true;
        }
        if self.zen {
            return false;
        }
        self.preview_visible || self.ai.size == crate::ai::AiSize::Full
    }

    pub fn ai_layout_visible(&self) -> bool {
        !self.zen && !self.preview_read
    }

    pub fn toggle_focus(&mut self) {
        self.leader = Leader::None;
        if self.zen {
            self.zen = false;
        }
        self.focus = !self.focus;
        self.explore = false;
        if self.focus && self.pane == Pane::Tree {
            self.pane = Pane::Editor;
        }
        self.save_session();
    }

    pub fn toggle_zen(&mut self) {
        self.leader = Leader::None;
        self.zen = !self.zen;
        if self.zen {
            self.collapse_ai();
            self.pane = Pane::Editor;
        }
        self.save_session();
    }

    pub fn toggle_explore(&mut self) {
        self.leader = Leader::None;
        if self.zen {
            self.zen = false;
        }
        self.explore = !self.explore;
        if self.explore {
            self.focus = false;
            self.pane = Pane::Tree;
        } else if self.pane == Pane::Tree {
            self.pane = Pane::Editor;
        }
        self.save_session();
    }

    pub fn leave_tree(&mut self) {
        self.pane = Pane::Editor;
        if (1..80).contains(&self.body_width) {
            self.explore = false;
        }
    }

    pub fn reveal_current_note(&mut self) {
        self.leader = Leader::None;
        if self.zen {
            self.zen = false;
        }
        self.tree.reveal_open();
        self.pane = Pane::Tree;
        if (1..80).contains(&self.body_width) {
            self.focus = false;
            self.explore = true;
        }
        self.save_session();
    }

    pub fn collapse_tree(&mut self) {
        self.leader = Leader::None;
        self.tree.collapse_all();
        self.pane = Pane::Tree;
        self.save_session();
    }

    pub fn vault_header_label(&self) -> String {
        self.vault
            .as_ref()
            .map(Vault::header_label)
            .unwrap_or_else(|| " no vault ".to_string())
    }

    pub fn footer_hint(&self, width: u16) -> String {
        if self.tree.filtering {
            return "↑↓ Move   Enter Open   Esc Back".to_string();
        }
        if matches!(self.modal, Some(Modal::VaultPicker { .. })) {
            let (f1, quit) = if width < 80 {
                ("F1:Settings", "^Q:Quit")
            } else {
                ("F1: Settings", "Ctrl+Q: Quit")
            };
            return fit_footer(
                width,
                &[f1],
                &["c: Create vault", "o: Open vault", "Enter: Open"],
                &[quit],
            );
        }
        if self.show_help || self.show_theme || self.modal.is_some() {
            return if width < 80 {
                "F1:Settings  Esc:Close  ^Q:Quit".to_string()
            } else {
                "F1: Settings  Esc: Close  Ctrl+Q: Quit".to_string()
            };
        }

        let (f1, quit) = if width < 80 {
            ("F1:Settings", "^Q:Quit")
        } else {
            ("F1: Settings", "Ctrl+Q: Quit")
        };
        let left = [f1];

        if self.leader != Leader::None {
            let (middle, cancel) = leader_footer(self.leader);
            return fit_footer(width, &left, middle, &[cancel]);
        }
        if self.ai.expanded() {
            let middle: &[&str] = if self.ai.rx.is_some() {
                &["Esc: Cancel"]
            } else {
                &["Enter: Send", "Esc: Close", "Tab: Cycle"]
            };
            return fit_footer(width, &left, middle, &[quit]);
        }
        if self.vault.is_none() {
            let mut middle = vec!["c: Create vault", "o: Open vault"];
            push_ai_off(self, &mut middle);
            return fit_footer(width, &left, &middle, &[quit]);
        }
        if self.preview_read {
            let middle: &[&str] = if self.preview_visual.is_some() {
                &["j/k: Extend", "y: Copy", "Esc: Cancel"]
            } else {
                &["j/k: Move", "v: Select", "y: Copy", "Esc: Back"]
            };
            return fit_footer(width, &left, middle, &[quit]);
        }
        let mut middle: Vec<&str> = match self.pane {
            Pane::Tree => vec![
                "j/k: Move",
                "Enter: Open",
                "a: New",
                "h/l: Folder",
                "/: Filter",
                "m: Move",
            ],
            Pane::Preview => {
                let mut hints = vec!["j/k: Scroll", "g/G: Ends", "Ctrl+click: Open"];
                if self.needs_tree_hint() {
                    hints.insert(0, "Space e: Tree");
                }
                hints
            }
            Pane::Editor => match self.editor.mode {
                dd_edit::Mode::Insert => vec!["Esc: Normal", "Ctrl+S: Save", "[[: Link"],
                dd_edit::Mode::Visual => vec!["y: Yank", "d: Delete", "Esc: Normal"],
                dd_edit::Mode::Command => vec!["Enter: Run", "Esc: Cancel"],
                dd_edit::Mode::Search => vec!["Enter: Find", "Esc: Cancel"],
                dd_edit::Mode::Normal if self.editor_is_blank() => {
                    let mut hints = vec!["n: New note", "t: Today's note", "i: Insert"];
                    if self.needs_tree_hint() {
                        hints.insert(0, "Space e: Tree");
                    }
                    hints
                }
                dd_edit::Mode::Normal => {
                    let mut hints = vec!["i: Insert", ":w: Save", "gf: Follow"];
                    if self.needs_tree_hint() {
                        hints.insert(0, "Space e: Tree");
                    }
                    hints
                }
            },
        };
        push_ai_off(self, &mut middle);
        fit_footer(width, &left, &middle, &[quit])
    }

    pub fn is_busy(&self) -> bool {
        self.git_rx.is_some() || self.ai.rx.is_some()
    }

    pub fn busy_status(&self) -> Option<&'static str> {
        if self.git_rx.is_some() {
            return self.busy_kind;
        }
        if self.ai.rx.is_some() {
            return Some("thinking");
        }
        None
    }
}

fn push_ai_off(app: &App, middle: &mut Vec<&str>) {
    if app.ai.size == crate::ai::AiSize::Collapsed
        && !app.ai.settings.enabled
        && app.ai_layout_visible()
    {
        middle.push("AI off");
    }
}

/// One footer row. Drops context tokens from the right when `width` is tight.
/// `left` and `right` stay, so F1 and quit (or Esc on a chord) remain.
fn fit_footer(width: u16, left: &[&str], middle: &[&str], right: &[&str]) -> String {
    let limit = width as usize;
    let mut mid: Vec<&str> = middle.to_vec();
    loop {
        let mut parts = Vec::with_capacity(left.len() + mid.len() + right.len());
        parts.extend_from_slice(left);
        parts.extend(mid.iter().copied());
        parts.extend_from_slice(right);
        let line = parts.join("  ");
        if line.chars().count() <= limit || mid.is_empty() {
            return line;
        }
        mid.pop();
    }
}

fn leader_footer(leader: Leader) -> (&'static [&'static str], &'static str) {
    match leader {
        Leader::None => (&[], "Esc cancel"),
        Leader::Space => (
            &[
                "Space…",
                "p preview",
                "P read",
                "ff files",
                "vv vault",
                "sg search",
                "nd daily",
            ],
            "Esc cancel",
        ),
        Leader::SpaceV => (&["Space v…", "v: vault picker"], "Esc: cancel"),
        Leader::SpaceF => (&["Space f…", "f: file finder"], "Esc: cancel"),
        Leader::SpaceS => (&["Space s…", "g: search notes"], "Esc: cancel"),
        Leader::SpaceT => (&["Space t…", "g: tag search"], "Esc: cancel"),
        Leader::SpaceB => (&["Space b…", "l: backlinks", "m: link map"], "Esc: cancel"),
        Leader::SpaceN => (&["Space n…", "d: today's note"], "Esc: cancel"),
        Leader::SpaceA => (&["Space a…", "i: AI card"], "Esc: cancel"),
    }
}

pub fn run(initial: Option<Vault>) -> Result<()> {
    let load = AppTheme::load();
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::from_load(load);
    app.attach_registry();
    app.apply_initial_vault(initial);
    let result = run_loop(&mut terminal, &mut app);

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    result
}

fn run_loop<B: ratatui::backend::Backend>(terminal: &mut Terminal<B>, app: &mut App) -> Result<()>
where
    B::Error: std::error::Error + Send + Sync + 'static,
{
    let mut needs_draw = true;
    while !app.should_quit {
        if app.poll_index() {
            needs_draw = true;
        }
        if app.poll_watch() {
            needs_draw = true;
        }
        if app.poll_ai() {
            needs_draw = true;
        }
        if app.poll_git() {
            needs_draw = true;
        }
        if crate::toasts::prune_toasts(&mut app.toasts) {
            needs_draw = true;
        }
        if needs_draw {
            terminal.draw(|frame| crate::draw::draw(frame, app))?;
            needs_draw = false;
        }
        let busy = app.is_busy();
        if event::poll(app.poll_timeout())? {
            if app.handle_event(event::read()?)? {
                needs_draw = true;
            }
        } else if busy {
            needs_draw = true;
        }
    }
    Ok(())
}

fn build_local_graph(
    idx: &dd_vault_core::Index,
    rel: &str,
) -> Result<crate::local_graph::LocalGraph, dd_vault_core::Error> {
    let title = idx
        .note_graph()?
        .nodes
        .into_iter()
        .find(|node| node.path == rel)
        .map(|node| node.title)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| rel.to_string());
    let incoming: Vec<(String, String)> = idx
        .backlinks(rel)?
        .into_iter()
        .map(|row| (row.src_path, row.src_title))
        .collect();
    let outgoing: Vec<(String, String)> = idx
        .outgoing(rel)?
        .into_iter()
        .filter(|row| !row.path.is_empty())
        .map(|row| (row.path, row.title))
        .collect();
    Ok(crate::local_graph::from_links(
        rel.to_string(),
        title,
        &incoming,
        &outgoing,
    ))
}

impl App {
    pub fn handle_event(&mut self, evt: Event) -> Result<bool> {
        crate::events::handle_event(self, evt)
    }
}
