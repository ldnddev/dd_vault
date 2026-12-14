//! Plan a one-file move, rewrite the links that would break, and undo both.
//!
//! The file list is read from disk. Resolution follows the same exact-path and
//! short-name rules as the vault index, so a stale index cannot report a clean
//! result. Ambiguous targets are listed and never rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::parse::{located_links, parse_note, LinkKind, LocatedLink};
use crate::tree::walk_tree;
use crate::{move_entry, read_vault_bytes, read_vault_text, write_vault_nofollow, Error};

const SCAN_LIMIT: u64 = 2_000_000;

/// Pointer travel, in pixels, before a press becomes a drag.
pub fn drag_started(dx: f32, dy: f32) -> bool {
    dx * dx + dy * dy >= 16.0
}

/// A closed folder expands after the pointer rests on it this long.
pub const DRAG_EXPAND_MS: u128 = 400;

pub fn hover_ready(elapsed_ms: u128) -> bool {
    elapsed_ms >= DRAG_EXPAND_MS
}

/// Expansion and scroll from before a drag. Cancel puts them back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragPlace {
    pub expanded: BTreeSet<PathBuf>,
    pub scroll: usize,
}

impl DragPlace {
    pub fn restore(self, expanded: &mut BTreeSet<PathBuf>, scroll: &mut usize) {
        *expanded = self.expanded;
        *scroll = self.scroll;
    }
}

/// Vault-relative folder label. The vault root is `/`.
pub fn folder_label(rel: &Path) -> String {
    if rel.as_os_str().is_empty() {
        "/".to_string()
    } else {
        let mut text = posix(rel);
        if !text.ends_with('/') {
            text.push('/');
        }
        text
    }
}

pub fn filter_folders(folders: &[PathBuf], query: &str) -> Vec<PathBuf> {
    let query = query.trim().to_lowercase();
    let mut out: Vec<PathBuf> = folders
        .iter()
        .filter(|rel| query.is_empty() || folder_label(rel).to_lowercase().contains(&query))
        .cloned()
        .collect();
    out.sort_by_key(|left| folder_label(left));
    out
}

/// Every folder, including the vault root as an empty path.
pub fn vault_folders(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut folders = vec![PathBuf::new()];
    fn walk(nodes: &[crate::tree::FsNode], folders: &mut Vec<PathBuf>) {
        for node in nodes {
            if node.is_dir() {
                folders.push(node.rel.clone());
                walk(&node.children, folders);
            }
        }
    }
    walk(&walk_tree(root)?, &mut folders);
    Ok(folders)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestChange {
    pub start: usize,
    pub end: usize,
    pub old_dst: String,
    pub new_dst: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteRewrite {
    pub rel: PathBuf,
    pub changes: Vec<DestChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmbiguousLink {
    pub note: PathBuf,
    pub shown: String,
    pub candidates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovePlan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub dest_dir: PathBuf,
    pub file_name: String,
    pub notes: Vec<NoteRewrite>,
    pub ambiguous: Vec<AmbiguousLink>,
    pub unverified: Vec<PathBuf>,
}

impl MovePlan {
    pub fn blocked(&self) -> bool {
        !self.ambiguous.is_empty() || !self.unverified.is_empty()
    }

    pub fn link_count(&self) -> usize {
        self.notes.iter().map(|note| note.changes.len()).sum()
    }

    pub fn summary(&self) -> String {
        format!(
            "Move {} to {}\nUpdate {} links in {} notes",
            file_name(&self.from),
            folder_label(&self.dest_dir),
            self.link_count(),
            self.notes.len()
        )
    }

    pub fn review_text(&self) -> String {
        let mut out = String::new();
        for note in &self.notes {
            out.push_str(&posix(&note.rel));
            out.push('\n');
            for change in &note.changes {
                out.push_str("  ");
                out.push_str(&change.old_dst);
                out.push_str("  →  ");
                out.push_str(&change.new_dst);
                out.push('\n');
            }
        }
        out
    }

    pub fn blocked_text(&self) -> String {
        let mut out = String::new();
        if !self.ambiguous.is_empty() {
            out.push_str("These links could name more than one file. Nothing was guessed.\n");
            for item in &self.ambiguous {
                out.push_str(&format!("{}\n  {}\n", item.note.display(), item.shown));
                for candidate in &item.candidates {
                    out.push_str(&format!("    {candidate}\n"));
                }
            }
        }
        if !self.unverified.is_empty() {
            out.push_str("These notes could not be read, so this is not a clean result.\n");
            for path in &self.unverified {
                out.push_str(&format!("  {}\n", path.display()));
            }
        }
        out.push_str("Retry or cancel. No files were changed.");
        out
    }

    pub fn toast(&self) -> String {
        let name = file_name(&self.from);
        let folder = self
            .dest_dir
            .file_name()
            .map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_else(|| "the vault".into());
        if self.notes.is_empty() {
            format!("Moved {name} to {folder}")
        } else {
            format!(
                "Moved {name} to {folder} · Updated {} links in {} notes",
                self.link_count(),
                self.notes.len()
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDraft {
    pub rel: PathBuf,
    pub text: String,
    pub dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftUpdate {
    pub path_before: PathBuf,
    pub path_after: PathBuf,
    pub text: String,
    pub wrote_disk: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoFile {
    pub path_before: PathBuf,
    pub path_after: PathBuf,
    pub wrote_disk: bool,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoMove {
    pub from: PathBuf,
    pub to: PathBuf,
    pub files: Vec<UndoFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedMove {
    pub undo: UndoMove,
    pub drafts: Vec<DraftUpdate>,
}

#[derive(Debug)]
pub enum MoveError {
    Message(String),
    Collision { dest: PathBuf },
    SamePlace,
    Stale { rel: PathBuf },
    Conflict { rel: PathBuf },
    Unresolved,
    RolledBack { cause: String, left: Vec<PathBuf> },
}

impl std::fmt::Display for MoveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MoveError::Message(text) => write!(f, "{text}"),
            MoveError::Collision { dest } => {
                write!(f, "{} already exists", dest.display())
            }
            MoveError::SamePlace => write!(f, "Already in this folder"),
            MoveError::Stale { rel } => {
                write!(f, "{} changed. The preview was rebuilt.", rel.display())
            }
            MoveError::Conflict { rel } => {
                write!(
                    f,
                    "{} changed after the move. Undo left it alone.",
                    rel.display()
                )
            }
            MoveError::Unresolved => write!(f, "Resolve the uncertain links before moving"),
            MoveError::RolledBack { cause, left } => {
                write!(f, "Move failed: {cause}.")?;
                if left.is_empty() {
                    write!(f, " Files were restored.")
                } else {
                    write!(f, " Still needs recovery:")?;
                    for path in left {
                        write!(f, " {}", path.display())?;
                    }
                    Ok(())
                }
            }
        }
    }
}

impl std::error::Error for MoveError {}

pub fn plan_move(
    root: &Path,
    from: &Path,
    dest_dir: &Path,
    new_name: Option<&str>,
) -> Result<MovePlan, MoveError> {
    let name = match new_name.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => text.to_string(),
        None => file_name(from),
    };
    crate::validate_entry_name(&name).map_err(|err| MoveError::Message(err.to_string()))?;
    if !is_file(root, from) {
        return Err(MoveError::Message(format!(
            "Move one file at a time ({})",
            from.display()
        )));
    }
    let parent = from.parent().unwrap_or(Path::new(""));
    if parent == dest_dir && file_name(from) == name {
        return Err(MoveError::SamePlace);
    }
    let to = if dest_dir.as_os_str().is_empty() {
        PathBuf::from(&name)
    } else {
        dest_dir.join(&name)
    };
    if is_present(root, &to) {
        return Err(MoveError::Collision { dest: to });
    }
    if !dest_dir.as_os_str().is_empty() && !is_dir(root, dest_dir) {
        return Err(MoveError::Message(format!(
            "Not a folder: {}",
            dest_dir.display()
        )));
    }
    let catalog = Catalog::load(root)?;
    let from_s = posix(from);
    let to_s = posix(&to);
    let after = catalog.moved(&from_s, &to_s);
    let mut notes: BTreeMap<PathBuf, Vec<DestChange>> = BTreeMap::new();
    let mut ambiguous = Vec::new();
    let mut unverified = catalog.unverified.clone();
    for (rel, text) in &catalog.texts {
        let containing = Path::new(rel);
        let ranges = code_ranges(text);
        for link in located_links(text) {
            if link.link.kind == LinkKind::Url || overlaps(&ranges, link.start, link.end) {
                continue;
            }
            let relative_only = link.link.kind == LinkKind::Md;
            let before = catalog.resolve(&link.link.dst_raw, containing, relative_only);
            let from_after = if rel == &from_s { &to_s } else { rel };
            let resolved_after =
                after.resolve(&link.link.dst_raw, Path::new(from_after), relative_only);
            let action = decide(&before, &resolved_after, rel == &from_s, &from_s, &to_s);
            match action {
                Action::Keep => {}
                Action::Ambiguous(candidates) => {
                    ambiguous.push(AmbiguousLink {
                        note: PathBuf::from(rel),
                        shown: link.link.dst_raw.clone(),
                        candidates,
                    });
                }
                Action::Rewrite(target) => {
                    let from_dir = Path::new(from_after)
                        .parent()
                        .unwrap_or(Path::new(""))
                        .to_path_buf();
                    let new_dst =
                        new_destination(link.link.kind, &link.link.dst_raw, &target, &from_dir);
                    if new_dst == link.link.dst_raw {
                        continue;
                    }
                    match destination_span(text, &link) {
                        Some((start, end)) if slice_at(text, start, end) == link.link.dst_raw => {
                            notes
                                .entry(PathBuf::from(rel))
                                .or_default()
                                .push(DestChange {
                                    start,
                                    end,
                                    old_dst: link.link.dst_raw.clone(),
                                    new_dst,
                                });
                        }
                        _ => unverified.push(PathBuf::from(rel)),
                    }
                }
            }
        }
    }
    unverified.sort();
    unverified.dedup();
    ambiguous.sort_by(|left, right| (&left.note, &left.shown).cmp(&(&right.note, &right.shown)));
    let notes = notes
        .into_iter()
        .map(|(rel, mut changes)| {
            changes.sort_by_key(|change| change.start);
            NoteRewrite { rel, changes }
        })
        .collect();
    Ok(MovePlan {
        from: from.to_path_buf(),
        to,
        dest_dir: dest_dir.to_path_buf(),
        file_name: name,
        notes,
        ambiguous,
        unverified,
    })
}

pub fn apply_rewrites(text: &str, changes: &[DestChange]) -> Option<String> {
    let mut ordered = anchor_changes(text, changes)?;
    ordered.sort_by_key(|change| change.start);
    for pair in ordered.windows(2) {
        if pair[0].end > pair[1].start {
            return None;
        }
    }
    let mut chars: Vec<char> = text.chars().collect();
    for change in ordered.iter().rev() {
        if change.end > chars.len() || change.start > change.end {
            return None;
        }
        let next: Vec<char> = change.new_dst.chars().collect();
        chars.splice(change.start..change.end, next);
    }
    Some(chars.into_iter().collect())
}

/// Keep the planned spans when they still match. A dirty draft may have shifted
/// them; then each old destination must still occur the same number of times.
fn anchor_changes(text: &str, changes: &[DestChange]) -> Option<Vec<DestChange>> {
    if changes.iter().all(|change| span_matches(text, change)) {
        return Some(changes.to_vec());
    }
    let ranges = code_ranges(text);
    let mut slots = Vec::new();
    for link in located_links(text) {
        if overlaps(&ranges, link.start, link.end) {
            continue;
        }
        let Some((start, end)) = destination_span(text, &link) else {
            continue;
        };
        if slice_at(text, start, end) != link.link.dst_raw {
            continue;
        }
        slots.push((start, end, link.link.dst_raw));
    }
    let mut used = vec![false; slots.len()];
    let mut out = Vec::with_capacity(changes.len());
    for change in changes {
        let need = changes
            .iter()
            .filter(|item| item.old_dst == change.old_dst)
            .count();
        let have = slots
            .iter()
            .filter(|(_, _, dst)| dst == &change.old_dst)
            .count();
        if need != have {
            return None;
        }
        let (index, slot) = slots
            .iter()
            .enumerate()
            .find(|(index, (_, _, dst))| !used[*index] && dst == &change.old_dst)?;
        used[index] = true;
        out.push(DestChange {
            start: slot.0,
            end: slot.1,
            old_dst: change.old_dst.clone(),
            new_dst: change.new_dst.clone(),
        });
    }
    Some(out)
}

fn span_matches(text: &str, change: &DestChange) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if change.end > chars.len() || change.start > change.end {
        return false;
    }
    let got: String = chars[change.start..change.end].iter().collect();
    got == change.old_dst
}

pub fn apply_move(
    root: &Path,
    plan: &MovePlan,
    drafts: &[OpenDraft],
) -> Result<AppliedMove, MoveError> {
    if plan.blocked() {
        return Err(MoveError::Unresolved);
    }
    if !is_file(root, &plan.from) {
        return Err(MoveError::Message(format!(
            "{} is no longer there",
            plan.from.display()
        )));
    }
    if is_present(root, &plan.to) {
        return Err(MoveError::Collision {
            dest: plan.to.clone(),
        });
    }
    let mut prepared = Vec::new();
    for note in &plan.notes {
        let draft = drafts.iter().find(|draft| draft.rel == note.rel);
        let current = match draft {
            Some(draft) => draft.text.clone(),
            None => read_vault_text(root, &note.rel, SCAN_LIMIT).map_err(|_| MoveError::Stale {
                rel: note.rel.clone(),
            })?,
        };
        let next = apply_rewrites(&current, &note.changes).ok_or_else(|| MoveError::Stale {
            rel: note.rel.clone(),
        })?;
        prepared.push(Prepared {
            rel: note.rel.clone(),
            before: current,
            after: next,
            wrote_disk: !draft.is_some_and(|draft| draft.dirty),
        });
    }
    let mut snapshots = Vec::new();
    for item in &prepared {
        if !item.wrote_disk {
            continue;
        }
        let bytes = read_vault_bytes(root, &item.rel, SCAN_LIMIT)
            .map_err(|err| MoveError::Message(err.to_string()))?;
        snapshots.push((item.rel.clone(), bytes));
        if let Err(err) = write_vault_nofollow(root, &item.rel, item.after.as_bytes()) {
            let left = restore_snapshots(root, &snapshots);
            return Err(MoveError::RolledBack {
                cause: err.to_string(),
                left,
            });
        }
    }
    if let Err(err) = move_entry(root, &plan.from, &plan.dest_dir, &plan.file_name) {
        let left = restore_snapshots(root, &snapshots);
        return Err(MoveError::RolledBack {
            cause: err.to_string(),
            left,
        });
    }
    let files = prepared
        .iter()
        .map(|item| UndoFile {
            path_before: item.rel.clone(),
            path_after: if item.rel == plan.from {
                plan.to.clone()
            } else {
                item.rel.clone()
            },
            wrote_disk: item.wrote_disk,
            before: item.before.clone(),
            after: item.after.clone(),
        })
        .collect();
    let drafts = prepared
        .iter()
        .filter(|item| drafts.iter().any(|draft| draft.rel == item.rel))
        .map(|item| DraftUpdate {
            path_before: item.rel.clone(),
            path_after: if item.rel == plan.from {
                plan.to.clone()
            } else {
                item.rel.clone()
            },
            text: item.after.clone(),
            wrote_disk: item.wrote_disk,
        })
        .collect();
    Ok(AppliedMove {
        undo: UndoMove {
            from: plan.from.clone(),
            to: plan.to.clone(),
            files,
        },
        drafts,
    })
}

pub fn undo_move(
    root: &Path,
    undo: &UndoMove,
    drafts: &[OpenDraft],
) -> Result<Vec<DraftUpdate>, MoveError> {
    if !is_present(root, &undo.to) {
        return Err(MoveError::Message(format!(
            "{} is no longer there",
            undo.to.display()
        )));
    }
    if is_present(root, &undo.from) {
        return Err(MoveError::Message(format!(
            "{} is not free",
            undo.from.display()
        )));
    }
    for file in &undo.files {
        if let Some(draft) = drafts.iter().find(|draft| draft.rel == file.path_after) {
            if draft.text != file.after {
                return Err(MoveError::Conflict {
                    rel: file.path_after.clone(),
                });
            }
        }
        if file.wrote_disk {
            let disk = read_vault_text(root, &file.path_after, SCAN_LIMIT).map_err(|_| {
                MoveError::Conflict {
                    rel: file.path_after.clone(),
                }
            })?;
            if disk != file.after {
                return Err(MoveError::Conflict {
                    rel: file.path_after.clone(),
                });
            }
        }
    }
    let parent = undo.from.parent().unwrap_or(Path::new(""));
    let name = file_name(&undo.from);
    if let Err(err) = move_entry(root, &undo.to, parent, &name) {
        return Err(MoveError::RolledBack {
            cause: err.to_string(),
            left: vec![undo.to.clone()],
        });
    }
    let mut left = Vec::new();
    for file in &undo.files {
        if !file.wrote_disk {
            continue;
        }
        if write_vault_nofollow(root, &file.path_before, file.before.as_bytes()).is_err() {
            left.push(file.path_before.clone());
        }
    }
    if !left.is_empty() {
        return Err(MoveError::RolledBack {
            cause: "a link could not be restored".into(),
            left,
        });
    }
    let updates = undo
        .files
        .iter()
        .filter(|file| drafts.iter().any(|draft| draft.rel == file.path_after))
        .map(|file| DraftUpdate {
            path_before: file.path_after.clone(),
            path_after: file.path_before.clone(),
            text: file.before.clone(),
            wrote_disk: file.wrote_disk,
        })
        .collect();
    Ok(updates)
}

struct Prepared {
    rel: PathBuf,
    before: String,
    after: String,
    wrote_disk: bool,
}

fn restore_snapshots(root: &Path, snapshots: &[(PathBuf, Vec<u8>)]) -> Vec<PathBuf> {
    let mut left = Vec::new();
    for (rel, bytes) in snapshots.iter().rev() {
        if write_vault_nofollow(root, rel, bytes).is_err() {
            left.push(rel.clone());
        }
    }
    left
}

enum Action {
    Keep,
    Rewrite(String),
    Ambiguous(Vec<String>),
}

fn decide(before: &Resolved, after: &Resolved, inside_moved: bool, from: &str, to: &str) -> Action {
    match before {
        Resolved::Exact(path) if path == from => match after {
            Resolved::Exact(next) if next == to => Action::Keep,
            _ => Action::Rewrite(to.to_string()),
        },
        Resolved::Exact(path) if inside_moved => match after {
            Resolved::Exact(next) if next == path => Action::Keep,
            _ => Action::Rewrite(path.clone()),
        },
        Resolved::Ambiguous(candidates)
            if inside_moved || candidates.iter().any(|path| path == from) =>
        {
            Action::Ambiguous(candidates.clone())
        }
        _ => Action::Keep,
    }
}

fn new_destination(kind: LinkKind, old: &str, target: &str, from_dir: &Path) -> String {
    match kind {
        LinkKind::Md => relative_posix(from_dir, Path::new(target)),
        LinkKind::Wiki | LinkKind::Embed => {
            if old.starts_with('.') {
                strip_md(relative_posix(from_dir, Path::new(target)), old)
            } else {
                strip_md(target.to_string(), old)
            }
        }
        LinkKind::Url => old.to_string(),
    }
}

fn strip_md(mut path: String, old: &str) -> String {
    if path.ends_with(".md") && !old.ends_with(".md") {
        path.truncate(path.len() - 3);
    }
    path
}

fn relative_posix(from_dir: &Path, target: &Path) -> String {
    let from = parts(from_dir);
    let to = parts(target);
    let mut shared = 0;
    while shared < from.len() && shared < to.len() && from[shared] == to[shared] {
        shared += 1;
    }
    let mut out = Vec::new();
    for _ in shared..from.len() {
        out.push("..".to_string());
    }
    out.extend(to[shared..].iter().cloned());
    if out.is_empty() {
        file_name(target)
    } else {
        out.join("/")
    }
}

#[derive(Clone, Debug)]
enum Resolved {
    Exact(String),
    Ambiguous(Vec<String>),
    Missing,
}

#[derive(Clone, Debug)]
struct NoteRec {
    path: String,
    title: String,
    aliases: Vec<String>,
}

#[derive(Clone, Debug)]
struct Catalog {
    files: BTreeSet<String>,
    notes: Vec<NoteRec>,
    texts: Vec<(String, String)>,
    unverified: Vec<PathBuf>,
}

impl Catalog {
    fn load(root: &Path) -> Result<Self, MoveError> {
        let nodes = walk_tree(root).map_err(|err| MoveError::Message(err.to_string()))?;
        let mut files = Vec::new();
        flatten(&nodes, &mut files);
        files.sort();
        let mut catalog = Catalog {
            files: files.iter().map(|path| posix(path)).collect(),
            notes: Vec::new(),
            texts: Vec::new(),
            unverified: Vec::new(),
        };
        for path in files {
            if !posix(&path).ends_with(".md") {
                continue;
            }
            match read_vault_text(root, &path, SCAN_LIMIT) {
                Ok(text) => {
                    let parsed = parse_note(&path, &text);
                    catalog.notes.push(NoteRec {
                        path: posix(&path),
                        title: parsed.title,
                        aliases: parsed.aliases,
                    });
                    catalog.texts.push((posix(&path), text));
                }
                Err(_) => catalog.unverified.push(path),
            }
        }
        Ok(catalog)
    }

    fn moved(&self, from: &str, to: &str) -> Self {
        let mut next = self.clone();
        next.files.remove(from);
        next.files.insert(to.to_string());
        for note in &mut next.notes {
            if note.path == from {
                note.path = to.to_string();
            }
        }
        next
    }

    fn resolve(&self, dst: &str, from: &Path, relative_only: bool) -> Resolved {
        for candidate in exact_candidates(dst, from) {
            if self.files.contains(&candidate) {
                return Resolved::Exact(candidate);
            }
        }
        if relative_only || dst.contains('/') || dst.contains('\\') {
            return Resolved::Missing;
        }
        let mut hits = Vec::new();
        if dst.contains('.') {
            for file in &self.files {
                if file_name_str(file) == dst
                    || file == dst
                    || file == &format!("notes/{dst}")
                    || file.ends_with(&format!("/{dst}"))
                {
                    hits.push(file.clone());
                }
            }
        } else {
            let filename = format!("{dst}.md");
            for note in &self.notes {
                let name = file_name_str(&note.path);
                if note.title == dst
                    || note.aliases.iter().any(|alias| alias == dst)
                    || name == filename
                    || note.path == filename
                    || note.path == format!("notes/{filename}")
                    || note.path.ends_with(&format!("/{filename}"))
                {
                    hits.push(note.path.clone());
                }
            }
        }
        hits.sort();
        hits.dedup();
        match hits.len() {
            0 => Resolved::Missing,
            1 => Resolved::Exact(hits.remove(0)),
            _ => Resolved::Ambiguous(hits),
        }
    }
}

fn exact_candidates(dst: &str, from: &Path) -> Vec<String> {
    let mut raws = vec![dst.to_string()];
    if let Some(parent) = from.parent() {
        if !parent.as_os_str().is_empty() {
            raws.push(posix(&parent.join(dst)));
        }
    }
    let mut out = Vec::new();
    for raw in raws {
        let Some(norm) = normalize_rel(&raw) else {
            continue;
        };
        push_unique(&mut out, norm.clone());
        if !norm.ends_with(".md") && !raw.ends_with('/') && !raw.ends_with('\\') {
            push_unique(&mut out, format!("{norm}.md"));
        }
    }
    out
}

fn normalize_rel(raw: &str) -> Option<String> {
    if raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn push_unique(out: &mut Vec<String>, path: String) {
    if !out.iter().any(|have| have == &path) {
        out.push(path);
    }
}

fn flatten(nodes: &[crate::tree::FsNode], files: &mut Vec<PathBuf>) {
    for node in nodes {
        if node.is_dir() {
            flatten(&node.children, files);
        } else {
            files.push(node.rel.clone());
        }
    }
}

fn destination_span(text: &str, link: &LocatedLink) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if link.end > chars.len() || link.start > link.end {
        return None;
    }
    let slice = &chars[link.start..link.end];
    let (local_start, local_end) = match link.link.kind {
        LinkKind::Wiki | LinkKind::Embed => {
            let open = slice.windows(2).position(|pair| pair == ['[', '['])? + 2;
            let inner = &slice[open..];
            let stop = inner
                .iter()
                .position(|ch| matches!(ch, '#' | '|' | ']'))
                .unwrap_or(inner.len());
            let (lead, trail) = trim_counts(&inner[..stop]);
            (open + lead, open + stop - trail)
        }
        LinkKind::Md => {
            let open = slice.iter().rposition(|ch| *ch == '(')? + 1;
            let close = slice.iter().rposition(|ch| *ch == ')')?;
            if close < open {
                return None;
            }
            let inside = &slice[open..close];
            let hash = inside
                .iter()
                .position(|ch| *ch == '#')
                .unwrap_or(inside.len());
            let (lead, trail) = trim_counts(&inside[..hash]);
            (open + lead, open + hash - trail)
        }
        LinkKind::Url => return None,
    };
    Some((link.start + local_start, link.start + local_end))
}

fn trim_counts(chars: &[char]) -> (usize, usize) {
    let lead = chars.iter().take_while(|ch| ch.is_whitespace()).count();
    let trail = chars
        .iter()
        .rev()
        .take_while(|ch| ch.is_whitespace())
        .count();
    if lead + trail >= chars.len() {
        (0, 0)
    } else {
        (lead, trail)
    }
}

fn code_ranges(src: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut ranges = Vec::new();
    let mut line_at = 0usize;
    let mut fence: Option<(char, usize, usize)> = None;
    loop {
        let mut line_end = line_at;
        while line_end < n && chars[line_end] != '\n' {
            line_end += 1;
        }
        if let Some((ch, len)) = fence_line(&chars[line_at..line_end]) {
            if let Some((open_ch, open_len, open_at)) = fence {
                if ch == open_ch && len >= open_len {
                    let close_end = if line_end < n { line_end + 1 } else { n };
                    ranges.push((open_at, close_end));
                    fence = None;
                }
            } else {
                fence = Some((ch, len, line_at));
            }
        }
        if line_end >= n {
            break;
        }
        line_at = line_end + 1;
    }
    if let Some((_, _, open_at)) = fence {
        ranges.push((open_at, n));
    }
    let mut index = 0usize;
    while index < n {
        if covered(&ranges, index) {
            index += 1;
            continue;
        }
        if chars[index] != '`' {
            index += 1;
            continue;
        }
        let mut len = 0usize;
        while index + len < n && chars[index + len] == '`' && !covered(&ranges, index + len) {
            len += 1;
        }
        let mut cursor = index + len;
        let mut closed = false;
        while cursor < n && !covered(&ranges, cursor) {
            if chars[cursor] == '`' {
                let mut run = 0usize;
                while cursor + run < n
                    && chars[cursor + run] == '`'
                    && !covered(&ranges, cursor + run)
                {
                    run += 1;
                }
                if run == len {
                    ranges.push((index, cursor + run));
                    index = cursor + run;
                    closed = true;
                    break;
                }
                cursor += run.max(1);
                continue;
            }
            cursor += 1;
        }
        if !closed {
            index += len.max(1);
        }
    }
    ranges
}

fn fence_line(line: &[char]) -> Option<(char, usize)> {
    let mut index = 0usize;
    while index < line.len() && index < 3 && line[index] == ' ' {
        index += 1;
    }
    if index >= line.len() {
        return None;
    }
    let ch = line[index];
    if ch != '`' && ch != '~' {
        return None;
    }
    let mut len = 0usize;
    while index < line.len() && line[index] == ch {
        len += 1;
        index += 1;
    }
    (len >= 3).then_some((ch, len))
}

fn covered(ranges: &[(usize, usize)], index: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| index >= *start && index < *end)
}

fn overlaps(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges
        .iter()
        .any(|(left, right)| start < *right && *left < end)
}

fn slice_at(text: &str, start: usize, end: usize) -> String {
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

fn is_file(root: &Path, rel: &Path) -> bool {
    crate::vault_entry(root, rel)
        .ok()
        .and_then(|path| std::fs::symlink_metadata(path).ok())
        .is_some_and(|meta| !meta.is_dir())
}

fn is_dir(root: &Path, rel: &Path) -> bool {
    crate::vault_entry(root, rel)
        .ok()
        .and_then(|path| std::fs::symlink_metadata(path).ok())
        .is_some_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
}

fn is_present(root: &Path, rel: &Path) -> bool {
    crate::vault_entry(root, rel)
        .ok()
        .is_some_and(|path| std::fs::symlink_metadata(path).is_ok())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_name_str(path: &str) -> String {
    file_name(Path::new(path))
}

fn posix(path: &Path) -> String {
    parts(path).join("/")
}

fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("notes/projects/Atlas")).unwrap();
        fs::create_dir_all(root.join("notes/projects/Beacon")).unwrap();
        fs::create_dir_all(root.join("notes/archive/Beacon")).unwrap();
        fs::write(
            root.join("notes/projects/Atlas/Review.md"),
            "![Chart](chart.png)\n",
        )
        .unwrap();
        fs::write(root.join("notes/projects/Atlas/chart.png"), "png").unwrap();
        fs::write(
            root.join("notes/projects/Atlas/Log.md"),
            "[Review](Review.md#budget)\n",
        )
        .unwrap();
        fs::write(
            root.join("notes/elsewhere.md"),
            "[[notes/projects/Atlas/Review#Budget|Costs]]\n",
        )
        .unwrap();
        fs::write(root.join("notes/only.md"), "See [[Review]] here.\n").unwrap();
        (dir, root)
    }

    fn text(root: &Path, rel: &str) -> String {
        fs::read_to_string(root.join(rel)).unwrap()
    }

    #[test]
    fn moving_review_updates_the_four_examples_and_undoes_them_together() {
        let (_dir, root) = sample();
        let from = Path::new("notes/projects/Atlas/Review.md");
        let dest = Path::new("notes/projects/Beacon");
        let plan = plan_move(&root, from, dest, None).unwrap();
        assert!(!plan.blocked());
        assert_eq!(plan.link_count(), 3);
        assert!(plan.review_text().contains("notes/projects/Beacon/Review"));
        assert!(plan.review_text().contains("../Beacon/Review.md"));
        assert!(plan.review_text().contains("../Atlas/chart.png"));
        assert!(!plan.notes.iter().any(|note| note.rel.ends_with("only.md")));
        let applied = apply_move(&root, &plan, &[]).unwrap();
        assert_eq!(
            text(&root, "notes/elsewhere.md"),
            "[[notes/projects/Beacon/Review#Budget|Costs]]\n"
        );
        assert_eq!(
            text(&root, "notes/projects/Atlas/Log.md"),
            "[Review](../Beacon/Review.md#budget)\n"
        );
        assert_eq!(
            text(&root, "notes/projects/Beacon/Review.md"),
            "![Chart](../Atlas/chart.png)\n"
        );
        assert_eq!(text(&root, "notes/only.md"), "See [[Review]] here.\n");
        assert!(!root.join("notes/projects/Atlas/Review.md").exists());
        undo_move(&root, &applied.undo, &[]).unwrap();
        assert_eq!(
            text(&root, "notes/projects/Atlas/Review.md"),
            "![Chart](chart.png)\n"
        );
        assert_eq!(
            text(&root, "notes/elsewhere.md"),
            "[[notes/projects/Atlas/Review#Budget|Costs]]\n"
        );
        assert!(!root.join("notes/projects/Beacon/Review.md").exists());
    }

    #[test]
    fn code_and_urls_stay_and_a_cancel_writes_nothing() {
        let (_dir, root) = sample();
        fs::write(
            root.join("notes/sample.md"),
            "```\n[[notes/projects/Atlas/Review]]\n```\n`[[notes/projects/Atlas/Review]]`\n[[notes/projects/Atlas/Review]]\nhttps://example.com/Review.md\n",
        )
        .unwrap();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        let sample = plan
            .notes
            .iter()
            .find(|note| note.rel.ends_with("sample.md"))
            .unwrap();
        assert_eq!(sample.changes.len(), 1);
        assert!(plan.review_text().contains("notes/sample.md"));
        let before = text(&root, "notes/projects/Atlas/Review.md");
        assert!(plan.summary().contains("Review.md"));
        assert_eq!(before, text(&root, "notes/projects/Atlas/Review.md"));
    }

    #[test]
    fn a_collision_ambiguous_name_and_a_failed_write_leave_the_vault_alone() {
        let (_dir, root) = sample();
        fs::write(root.join("notes/projects/Beacon/Plan.md"), "beacon\n").unwrap();
        fs::write(root.join("notes/projects/Atlas/Plan.md"), "atlas\n").unwrap();
        fs::write(root.join("notes/other.md"), "[[Plan]]\n").unwrap();
        let collision = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Plan.md"),
            Path::new("notes/projects/Beacon"),
            None,
        );
        assert!(matches!(collision, Err(MoveError::Collision { .. })));
        assert_eq!(text(&root, "notes/projects/Atlas/Plan.md"), "atlas\n");
        let same = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Atlas"),
            None,
        );
        assert!(matches!(same, Err(MoveError::SamePlace)));
        let ambiguous = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Plan.md"),
            Path::new("notes/archive"),
            Some("Plan2.md"),
        )
        .unwrap();
        assert!(ambiguous.blocked());
        assert!(ambiguous
            .ambiguous
            .iter()
            .any(|item| item.shown == "Plan" && item.candidates.len() == 2));
        assert!(matches!(
            apply_move(&root, &ambiguous, &[]),
            Err(MoveError::Unresolved)
        ));
        assert!(root.join("notes/projects/Atlas/Plan.md").exists());
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        crate::fail_next_replace();
        let failed = apply_move(&root, &plan, &[]).unwrap_err();
        assert!(matches!(failed, MoveError::RolledBack { .. }), "{failed}");
        assert_eq!(
            text(&root, "notes/projects/Atlas/Review.md"),
            "![Chart](chart.png)\n"
        );
        assert!(text(&root, "notes/elsewhere.md").contains("Atlas/Review"));
    }

    #[test]
    fn a_later_edit_blocks_undo_and_a_dirty_draft_is_not_written() {
        let (_dir, root) = sample();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        let draft = OpenDraft {
            rel: PathBuf::from("notes/projects/Atlas/Review.md"),
            text: "unsaved\n![Chart](chart.png)\n".into(),
            dirty: true,
        };
        let applied = apply_move(&root, &plan, &[draft]).unwrap();
        assert_eq!(
            text(&root, "notes/projects/Beacon/Review.md"),
            "![Chart](chart.png)\n"
        );
        assert_eq!(
            applied.drafts[0].text,
            "unsaved\n![Chart](../Atlas/chart.png)\n"
        );
        assert!(!applied.drafts[0].wrote_disk);
        fs::write(root.join("notes/elsewhere.md"), "edited after the move\n").unwrap();
        let blocked = undo_move(&root, &applied.undo, &[]).unwrap_err();
        assert!(matches!(blocked, MoveError::Conflict { .. }));
        assert!(root.join("notes/projects/Beacon/Review.md").exists());
        assert!(text(&root, "notes/elsewhere.md").starts_with("edited"));
    }

    #[test]
    fn a_changed_span_is_stale_and_writes_nothing() {
        let (_dir, root) = sample();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        fs::write(
            root.join("notes/elsewhere.md"),
            "[[notes/projects/Atlas/Other#Budget|Costs]]\n",
        )
        .unwrap();
        let failed = apply_move(&root, &plan, &[]).unwrap_err();
        assert!(matches!(failed, MoveError::Stale { .. }), "{failed}");
        assert!(root.join("notes/projects/Atlas/Review.md").is_file());
        assert_eq!(
            text(&root, "notes/projects/Atlas/Review.md"),
            "![Chart](chart.png)\n"
        );
        assert!(text(&root, "notes/projects/Atlas/Log.md").contains("(Review.md#budget)"));
        assert!(text(&root, "notes/elsewhere.md").contains("Other"));
    }

    #[test]
    fn a_renamed_collision_uses_the_new_file_name() {
        let (_dir, root) = sample();
        fs::write(root.join("notes/projects/Beacon/Review.md"), "kept\n").unwrap();
        fs::remove_file(root.join("notes/only.md")).unwrap();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            Some("Review2.md"),
        )
        .unwrap();
        apply_move(&root, &plan, &[]).unwrap();
        assert_eq!(text(&root, "notes/projects/Beacon/Review.md"), "kept\n");
        assert!(text(&root, "notes/elsewhere.md").contains("Beacon/Review2"));
    }

    #[test]
    fn an_unreadable_note_blocks_a_clean_result() {
        let (_dir, root) = sample();
        fs::write(root.join("notes/bad.md"), [0xff, 0xfe]).unwrap();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        assert!(plan.unverified.iter().any(|path| path.ends_with("bad.md")));
        assert!(plan.blocked());
    }

    #[test]
    fn folder_search_keeps_the_root_and_distinguishes_beacon() {
        let (_dir, root) = sample();
        let folders = vault_folders(&root).unwrap();
        let hits = filter_folders(&folders, "bea");
        let labels: Vec<_> = hits.iter().map(|path| folder_label(path)).collect();
        assert_eq!(
            labels,
            vec![
                "notes/archive/Beacon/".to_string(),
                "notes/projects/Beacon/".to_string(),
            ]
        );
        assert!(filter_folders(&folders, "")
            .iter()
            .any(|path| path.as_os_str().is_empty()));
    }

    #[test]
    fn a_canceled_drag_restores_the_branches_it_opened() {
        let mut expanded = BTreeSet::from([PathBuf::from("notes/projects/Atlas")]);
        let place = DragPlace {
            expanded: expanded.clone(),
            scroll: 4,
        };
        expanded.insert(PathBuf::from("notes/projects/Beacon"));
        let mut scroll = 9usize;
        assert!(!drag_started(3.0, 0.0));
        assert!(drag_started(4.0, 0.0));
        assert!(!hover_ready(399));
        assert!(hover_ready(400));
        place.restore(&mut expanded, &mut scroll);
        assert_eq!(
            expanded,
            BTreeSet::from([PathBuf::from("notes/projects/Atlas")])
        );
        assert_eq!(scroll, 4);
    }

    #[test]
    fn a_failed_rename_rolls_the_link_writes_back() {
        let (_dir, root) = sample();
        let plan = plan_move(
            &root,
            Path::new("notes/projects/Atlas/Review.md"),
            Path::new("notes/projects/Beacon"),
            None,
        )
        .unwrap();
        crate::fs_ops::fail_next_move_rename();
        let failed = apply_move(&root, &plan, &[]).unwrap_err();
        assert!(matches!(failed, MoveError::RolledBack { left, .. } if left.is_empty()));
        assert_eq!(
            text(&root, "notes/elsewhere.md"),
            "[[notes/projects/Atlas/Review#Budget|Costs]]\n"
        );
        assert!(root.join("notes/projects/Atlas/Review.md").exists());
    }
}
