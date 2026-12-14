//! Decisions shared by the terminal and the desktop window.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::Error;

/// SHA-256 of file bytes. The same bytes always produce the same stamp.
pub fn content_stamp(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// In-process stamp of editor text. Used to see whether a note changed while
/// an AI reply was in flight. It is not stored on disk.
pub fn text_stamp(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub fn is_missing(err: &Error) -> bool {
    match err {
        Error::NotFound(_) => true,
        Error::Io(io) => io.kind() == std::io::ErrorKind::NotFound,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskSave {
    /// The file on disk is the revision the editor already accounted for.
    Write,
    /// Disk holds a revision the editor has not acknowledged.
    Conflict,
}

/// `seen` is the stamp of the disk revision the user last opened, saved, or
/// explicitly kept. A missing file is a create, not a conflict.
pub fn classify_disk_save(editor: &str, disk: Option<&[u8]>, seen: Option<&str>) -> DiskSave {
    let Some(disk) = disk else {
        return DiskSave::Write;
    };
    let stamp = content_stamp(disk);
    if seen == Some(stamp.as_str()) || disk == editor.as_bytes() {
        DiskSave::Write
    } else {
        DiskSave::Conflict
    }
}

/// True when the reply still belongs on the note that requested it.
pub fn ai_targets_current(
    anchor_vault: &Path,
    anchor_note: Option<&str>,
    anchor_stamp: u64,
    vault: Option<&Path>,
    note: Option<&str>,
    text: &str,
) -> bool {
    vault == Some(anchor_vault) && note == anchor_note && text_stamp(text) == anchor_stamp
}

/// Changed lines for the conflict Compare view. Identical lines are omitted.
pub fn brief_diff(editor: &str, disk: &str, max_lines: usize) -> String {
    let left: Vec<&str> = editor.lines().collect();
    let right: Vec<&str> = disk.lines().collect();
    let mut out = Vec::new();
    let rows = left.len().max(right.len());
    for i in 0..rows {
        let ours = left.get(i).copied();
        let theirs = right.get(i).copied();
        if ours == theirs {
            continue;
        }
        let line_no = i + 1;
        match (ours, theirs) {
            (Some(ours), Some(theirs)) => {
                out.push(format!("{line_no} editor: {ours}"));
                out.push(format!("{line_no} disk:   {theirs}"));
            }
            (Some(ours), None) => out.push(format!("{line_no} editor: {ours}")),
            (None, Some(theirs)) => out.push(format!("{line_no} disk:   {theirs}")),
            (None, None) => {}
        }
        if out.len() >= max_lines {
            out.push("…".into());
            break;
        }
    }
    if out.is_empty() {
        "No line changes. The copies differ only by a trailing newline.".into()
    } else {
        out.join("\n")
    }
}

/// `notes/Plan.md` becomes `notes/Plan.copy.md`, then `notes/Plan.copy-2.md`.
pub fn copy_sibling(rel: &Path, n: u32) -> PathBuf {
    let stem = rel
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("note");
    let ext = rel.extension().and_then(|ext| ext.to_str()).unwrap_or("md");
    let name = if n <= 1 {
        format!("{stem}.copy.{ext}")
    } else {
        format!("{stem}.copy-{n}.{ext}")
    };
    match rel.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

/// Height of the preview pane. `None` hides the split and leaves the user's
/// preview preference alone. `saved_split` of 0 uses the automatic height.
///
/// The editor keeps at least 5 rows and the preview at least 6, which is the
/// room a bordered preview needs. A shorter body used to call `clamp(6, 5)`.
pub fn preview_split_rows(right_height: u16, saved_split: u16) -> Option<u16> {
    const MIN_EDITOR: u16 = 5;
    const MIN_PREVIEW: u16 = 6;
    if right_height < MIN_EDITOR + MIN_PREVIEW {
        return None;
    }
    let max_h = right_height - MIN_EDITOR;
    let auto = ((right_height * 2) / 5).clamp(MIN_PREVIEW, max_h);
    let height = if saved_split > 0 {
        saved_split.clamp(MIN_PREVIEW, max_h)
    } else {
        auto
    };
    Some(height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_share_a_stamp_and_a_normal_save_is_not_a_conflict() {
        let stamp = content_stamp(b"hello");
        assert_eq!(stamp, content_stamp(b"hello"));
        assert_ne!(stamp, content_stamp(b"hello!"));
        assert_eq!(
            classify_disk_save("hello", Some(b"hello"), Some(&stamp)),
            DiskSave::Write
        );
        assert_eq!(
            classify_disk_save("edited", Some(b"hello"), Some(&stamp)),
            DiskSave::Write
        );
        assert_eq!(
            classify_disk_save("edited", Some(b"newer"), Some(&stamp)),
            DiskSave::Conflict
        );
        assert_eq!(classify_disk_save("edited", None, Some(&stamp)), DiskSave::Write);
        assert_eq!(
            classify_disk_save("edited", Some(b"edited"), None),
            DiskSave::Write
        );
    }

    #[test]
    fn ai_reply_stays_on_the_note_that_asked() {
        let vault = Path::new("/tmp/vault");
        let stamp = text_stamp("one");
        assert!(ai_targets_current(
            vault,
            Some("one.md"),
            stamp,
            Some(vault),
            Some("one.md"),
            "one"
        ));
        assert!(!ai_targets_current(
            vault,
            Some("one.md"),
            stamp,
            Some(vault),
            Some("two.md"),
            "two"
        ));
        assert!(!ai_targets_current(
            vault,
            Some("one.md"),
            stamp,
            Some(Path::new("/tmp/other")),
            Some("one.md"),
            "one"
        ));
        assert!(!ai_targets_current(
            vault,
            Some("one.md"),
            stamp,
            Some(vault),
            Some("one.md"),
            "one edited"
        ));
    }

    #[test]
    fn copy_names_and_preview_room() {
        assert_eq!(
            copy_sibling(Path::new("notes/Plan.md"), 1),
            PathBuf::from("notes/Plan.copy.md")
        );
        assert_eq!(
            copy_sibling(Path::new("notes/Plan.md"), 2),
            PathBuf::from("notes/Plan.copy-2.md")
        );
        assert_eq!(preview_split_rows(10, 0), None);
        assert_eq!(preview_split_rows(9, 0), None);
        assert_eq!(preview_split_rows(11, 0), Some(6));
        assert_eq!(preview_split_rows(20, 0), Some(8));
        assert_eq!(preview_split_rows(20, 50), Some(15));
        let diff = brief_diff("a\nb\n", "a\nc\n", 10);
        assert!(diff.contains("2 editor: b"), "{diff}");
        assert!(diff.contains("2 disk:   c"), "{diff}");
        assert!(!diff.contains("1 editor"), "{diff}");
    }
}
