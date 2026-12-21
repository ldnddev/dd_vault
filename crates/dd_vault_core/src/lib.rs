//! Vault model, file ops, git, SQLite index, search, and config.

mod config;
mod daily;
mod error;
mod fs_ops;
mod git;
mod guard;
mod index;
mod jump;
mod move_links;
mod open_ext;
mod parse;
mod paths;
mod registry;
mod reindex;
mod session;
mod skip;
mod tree;
mod tree_state;
mod vault;

pub use config::VaultConfig;
pub use daily::{daily_rel, ensure_daily, today_ymd};
pub use error::Error;
pub use fs_ops::{
    confined_path, count_entry_files, create_dir, create_file, delete_entry, fail_next_replace,
    move_entry, notes_file_rel, read_prefix_nofollow, read_vault_bytes, read_vault_text,
    rel_from_root, remap_moved_path, rename_entry, resolve_inside, restore_trash,
    symlink_target_escapes, trash_entry, validate_entry_name, vault_entry, wikilink_new_rel,
    write_vault_file, write_vault_nofollow, TrashRestore,
};
pub use git::{
    commit, load_secret_patterns, pull, push, status, usable_credentials, GitCtx, GitOpResult,
    GitState, GitStatus, BUILTIN_SECRET_NEEDLES,
};
pub use guard::{
    ai_targets_current, brief_diff, classify_disk_save, content_stamp, copy_sibling, is_missing,
    preview_split_rows, text_stamp, DiskSave,
};
pub use index::{
    link_health, link_map_rows, marked_parts, Backlink, FileHit, GraphEdge, GraphNode, Index,
    LinkHealth, MapLink, MapRow, NoteGraph, ResolvedLink,
};
pub use jump::{Jump, JumpList};
pub use move_links::{
    apply_move, apply_rewrites, drag_started, filter_folders, folder_label, hover_ready, plan_move,
    undo_move, vault_folders, AmbiguousLink, AppliedMove, DestChange, DraftUpdate, DragPlace,
    MoveError, MovePlan, NoteRewrite, OpenDraft, UndoFile, UndoMove, DRAG_EXPAND_MS,
};
pub use open_ext::{external_open_target, launch_default_app};
pub use parse::{
    is_external_url, link_at, located_links, parse_note, LinkKind, LocatedLink, ParsedLink,
    ParsedNote,
};
pub use paths::Paths;
pub use registry::{Registry, VaultEntry};
pub use reindex::{reindex, ReindexReport};
pub use session::Session;
pub use skip::{skip_dir_name, skip_entry_name, skip_file_name};
pub use tree::{walk_tree, FsNode, NodeKind};
pub use tree_state::{
    focused_tree_cols, left_ellipsis, middle_ellipsis, name_column_budget, row_label,
    tree_title_text, TreeState, VisibleRow, FILTER_EMPTY,
};
pub use vault::{init, open, Vault, DEFAULT_VAULT_CONFIG, GITIGNORE};

#[cfg(test)]
mod tests;
