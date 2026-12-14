use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Error;

#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NOFOLLOW: i32 = 0x20000;
#[cfg(any(target_os = "macos", target_os = "ios"))]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios"
    ))
))]
const O_NOFOLLOW: i32 = 0;

thread_local! {
    static FAIL_REPLACE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static FAIL_MOVE_RENAME: Cell<bool> = const { Cell::new(false) };
}

/// The next atomic replace fails after the temporary file is written.
///
/// Tests in other crates call this. A release build leaves the flag unset.
pub fn fail_next_replace() {
    FAIL_REPLACE.with(|flag| flag.set(true));
}

fn take_replace_failure() -> bool {
    FAIL_REPLACE.with(|flag| {
        let fail = flag.get();
        if fail {
            flag.set(false);
        }
        fail
    })
}

/// The next [`move_entry`] rename fails before the file is moved.
#[cfg(test)]
pub(crate) fn fail_next_move_rename() {
    FAIL_MOVE_RENAME.with(|flag| flag.set(true));
}

fn take_move_rename_failure() -> bool {
    #[cfg(test)]
    {
        FAIL_MOVE_RENAME.with(|flag| {
            let fail = flag.get();
            if fail {
                flag.set(false);
            }
            fail
        })
    }
    #[cfg(not(test))]
    {
        false
    }
}

pub fn validate_entry_name(name: &str) -> Result<(), Error> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(Error::InvalidEntryName(name.to_string()));
    }
    Ok(())
}

/// Relative path for a note the user names on first save. Always under `notes/`.
pub fn notes_file_rel(draft: &str) -> Result<PathBuf, Error> {
    let trimmed = draft.trim();
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return Err(Error::InvalidEntryName(trimmed.to_string()));
    }
    validate_entry_name(trimmed)?;
    let file = if trimmed.contains('.') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.md")
    };
    Ok(PathBuf::from("notes").join(file))
}

/// Join `rel` onto `root`, rejecting absolute paths and `..`.
///
/// This is a lexical check only. Callers that read or write must use
/// [`confined_path`] so a directory symlink cannot point the result outside the vault.
pub fn resolve_inside(root: &Path, rel: &Path) -> Result<PathBuf, Error> {
    ensure_lexical(rel)?;
    Ok(root.join(rel))
}

/// Absolute path of `rel` inside `root`.
///
/// Intermediate symlinks are resolved and must stay inside `root`. The final
/// component is not followed, so deleting or renaming removes the symlink itself.
pub fn vault_entry(root: &Path, rel: &Path) -> Result<PathBuf, Error> {
    walk(root, rel, false)
}

/// Like [`vault_entry`], but a final symlink is resolved when its target stays inside the vault.
pub fn confined_path(root: &Path, rel: &Path) -> Result<PathBuf, Error> {
    let path = walk(root, rel, true)?;
    if fs::symlink_metadata(&path).is_ok() {
        let root = fs::canonicalize(root)?;
        let canon =
            fs::canonicalize(&path).map_err(|_| Error::OutsideVault(rel.display().to_string()))?;
        if !canon.starts_with(&root) {
            return Err(Error::OutsideVault(rel.display().to_string()));
        }
        return Ok(canon);
    }
    Ok(path)
}

pub fn read_vault_bytes(root: &Path, rel: &Path, max_bytes: u64) -> Result<Vec<u8>, Error> {
    let path = confined_path(root, rel)?;
    read_nofollow(&path, max_bytes)
}

pub fn read_vault_text(root: &Path, rel: &Path, max_bytes: u64) -> Result<String, Error> {
    let path = confined_path(root, rel)?;
    let bytes = read_nofollow(&path, max_bytes)?;
    String::from_utf8(bytes).map_err(|_| Error::Config(format!("not utf-8: {}", path.display())))
}

pub fn write_vault_file(root: &Path, rel: &Path, bytes: &[u8]) -> Result<PathBuf, Error> {
    let path = confined_path(root, rel)?;
    write_nofollow(&path, bytes)?;
    Ok(path)
}

/// Write `bytes` to `rel` and refuse to follow a final symlink.
///
/// [`write_vault_file`] follows an in-vault symlink so an alias edits its target.
/// Conflict files and `.gitignore` must stay on the path git named, or a link
/// can be aimed outside the vault between the check and the write.
pub fn write_vault_nofollow(root: &Path, rel: &Path, bytes: &[u8]) -> Result<PathBuf, Error> {
    let path = vault_entry(root, rel)?;
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(Error::OutsideVault(rel.display().to_string()));
        }
    }
    write_nofollow(&path, bytes)?;
    Ok(path)
}

/// Read at most `max_bytes` without following a final symlink.
pub fn read_prefix_nofollow(path: &Path, max_bytes: u64) -> Result<Vec<u8>, Error> {
    read_limited(path, max_bytes, true)
}

pub fn symlink_target_escapes(root: &Path, link_path: &Path) -> Result<bool, Error> {
    let target = fs::read_link(link_path)?;
    let resolved = if target.is_absolute() {
        target
    } else {
        link_path.parent().unwrap_or(root).join(target)
    };
    let root = fs::canonicalize(root)?;
    match fs::canonicalize(&resolved) {
        Ok(canon) => Ok(!canon.starts_with(&root)),
        Err(_) => match normalize_lexical(&resolved) {
            Some(lexical) => Ok(!lexical.starts_with(&root)),
            None => Ok(true),
        },
    }
}

pub fn create_file(root: &Path, rel: &Path) -> Result<PathBuf, Error> {
    let dest = confined_path(root, rel)?;
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(Error::AlreadyExists(dest));
    }
    write_nofollow(&dest, b"")?;
    Ok(dest)
}

pub fn create_dir(root: &Path, rel: &Path) -> Result<PathBuf, Error> {
    let dest = confined_path(root, rel)?;
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(Error::AlreadyExists(dest));
    }
    fs::create_dir_all(&dest)?;
    Ok(dest)
}

pub fn rename_entry(root: &Path, from_rel: &Path, new_name: &str) -> Result<PathBuf, Error> {
    validate_entry_name(new_name)?;
    let from = vault_entry(root, from_rel)?;
    if fs::symlink_metadata(&from).is_err() {
        return Err(Error::NotFound(from));
    }
    let dest = from.parent().unwrap_or(root).join(new_name);
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(Error::AlreadyExists(dest));
    }
    fs::rename(&from, &dest)?;
    Ok(dest)
}

/// Move one file into `dest_dir` under `new_name`.
///
/// `rename_entry` stays a same-folder rename. An empty `dest_dir` is the vault
/// root. The destination is never replaced.
pub fn move_entry(
    root: &Path,
    from_rel: &Path,
    dest_dir: &Path,
    new_name: &str,
) -> Result<PathBuf, Error> {
    validate_entry_name(new_name)?;
    if protected_rel(from_rel) || protected_rel(dest_dir) {
        return Err(Error::OutsideVault(from_rel.display().to_string()));
    }
    let from = vault_entry(root, from_rel)?;
    let from_meta = fs::symlink_metadata(&from).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound(from.clone())
        } else {
            Error::Io(err)
        }
    })?;
    if from_meta.is_dir() {
        return Err(Error::InvalidEntryName(from_rel.display().to_string()));
    }
    let parent = if dest_dir.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        let dir = vault_entry(root, dest_dir)?;
        let meta = fs::symlink_metadata(&dir).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                Error::NotFound(dir.clone())
            } else {
                Error::Io(err)
            }
        })?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(Error::NotDirectory(dir));
        }
        dir
    };
    let dest = parent.join(new_name);
    if from == dest {
        return Ok(dest);
    }
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(Error::AlreadyExists(dest));
    }
    if take_move_rename_failure() {
        return Err(Error::Io(std::io::Error::other("injected rename failure")));
    }
    fs::rename(&from, &dest)?;
    Ok(dest)
}

fn protected_rel(rel: &Path) -> bool {
    rel.components().any(|component| match component {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            crate::skip::skip_dir_name(&name) || crate::skip::skip_file_name(&name)
        }
        Component::ParentDir | Component::RootDir | Component::Prefix(_) => true,
        Component::CurDir => false,
    })
}

/// Move `rel` into `meta_dir/trash` so it can be restored.
pub fn trash_entry(root: &Path, meta_dir: &Path, rel: &Path) -> Result<PathBuf, Error> {
    let dest = vault_entry(root, rel)?;
    let meta = fs::symlink_metadata(&dest).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound(dest.clone())
        } else {
            Error::Io(err)
        }
    })?;
    if meta.file_type().is_symlink() {
        return Err(Error::OutsideVault(rel.display().to_string()));
    }
    let trash_root = meta_dir.join("trash");
    fs::create_dir_all(&trash_root)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let leaf = rel
        .file_name()
        .map(|name| name.to_string_lossy().replace(['/', '\\'], "_"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "item".into());
    let mut bucket = trash_root.join(format!("{stamp}-{leaf}"));
    let mut n = 1;
    while bucket.exists() {
        n += 1;
        bucket = trash_root.join(format!("{stamp}-{leaf}-{n}"));
    }
    fs::create_dir(&bucket)?;
    fs::write(bucket.join("original"), rel.to_string_lossy().as_bytes())?;
    fs::rename(&dest, bucket.join("payload"))?;
    Ok(bucket)
}

/// How many files a restore put back, and how many newer files it left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrashRestore {
    pub restored: usize,
    pub skipped: usize,
}

/// Put a trashed entry back. A file already at the destination stays when it is newer.
pub fn restore_trash(root: &Path, bucket: &Path) -> Result<TrashRestore, Error> {
    let original = fs::read_to_string(bucket.join("original"))?;
    let rel = PathBuf::from(original.trim());
    let payload = bucket.join("payload");
    let mut restored = 0;
    let mut skipped = 0;
    restore_node(root, &rel, &payload, &mut restored, &mut skipped)?;
    if skipped == 0 {
        let _ = fs::remove_dir_all(bucket);
    }
    Ok(TrashRestore { restored, skipped })
}

fn restore_node(
    root: &Path,
    rel: &Path,
    src: &Path,
    restored: &mut usize,
    skipped: &mut usize,
) -> Result<(), Error> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return place_file(root, rel, src, restored, skipped);
    }
    let dest_dir = vault_entry(root, rel)?;
    if fs::symlink_metadata(&dest_dir).is_err() {
        fs::create_dir_all(&dest_dir)?;
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        restore_node(
            root,
            &rel.join(entry.file_name()),
            &entry.path(),
            restored,
            skipped,
        )?;
    }
    Ok(())
}

fn place_file(
    root: &Path,
    rel: &Path,
    src: &Path,
    restored: &mut usize,
    skipped: &mut usize,
) -> Result<(), Error> {
    let dest = vault_entry(root, rel)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Ok(dest_meta) = fs::symlink_metadata(&dest) {
        if dest_meta.is_dir() {
            *skipped += 1;
            return Ok(());
        }
        let dest_time = dest_meta.modified().unwrap_or(UNIX_EPOCH);
        let src_time = fs::symlink_metadata(src)
            .and_then(|meta| meta.modified())
            .unwrap_or(UNIX_EPOCH);
        if dest_time > src_time {
            *skipped += 1;
            return Ok(());
        }
        fs::remove_file(&dest)?;
    }
    if fs::rename(src, &dest).is_err() {
        fs::copy(src, &dest)?;
        fs::remove_file(src)?;
    }
    *restored += 1;
    Ok(())
}

/// Files under `rel`. A single file counts as one. Symlinks are not followed.
pub fn count_entry_files(root: &Path, rel: &Path) -> Result<usize, Error> {
    let dest = vault_entry(root, rel)?;
    Ok(count_files(&dest))
}

fn count_files(path: &Path) -> usize {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return 1;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| count_files(&entry.path()))
        .sum()
}

/// Path after `from` was renamed to `to`. Descendants move with the folder.
pub fn remap_moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    if from.as_os_str().is_empty() {
        return None;
    }
    if path == from {
        return Some(to.to_path_buf());
    }
    if path.starts_with(from) {
        let rest = path.strip_prefix(from).ok()?;
        return Some(to.join(rest));
    }
    None
}

pub fn delete_entry(root: &Path, rel: &Path) -> Result<(), Error> {
    let dest = vault_entry(root, rel)?;
    let meta = fs::symlink_metadata(&dest).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound(dest.clone())
        } else {
            Error::Io(err)
        }
    })?;
    if meta.is_dir() {
        fs::remove_dir_all(&dest)?;
    } else {
        fs::remove_file(&dest)?;
    }
    Ok(())
}

fn ensure_lexical(rel: &Path) -> Result<(), Error> {
    if rel.as_os_str().is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::Prefix(_) | Component::RootDir | Component::ParentDir
            )
        })
    {
        return Err(Error::InvalidEntryName(rel.display().to_string()));
    }
    let has_normal = rel.components().any(|c| matches!(c, Component::Normal(_)));
    if !has_normal {
        return Err(Error::InvalidEntryName(rel.display().to_string()));
    }
    Ok(())
}

fn normal_parts(rel: &Path) -> Result<Vec<std::ffi::OsString>, Error> {
    ensure_lexical(rel)?;
    let mut out = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => out.push(s.to_os_string()),
            Component::CurDir => {}
            _ => return Err(Error::InvalidEntryName(rel.display().to_string())),
        }
    }
    Ok(out)
}

/// Walk `rel` under the canonical vault root.
///
/// `follow_final` resolves a final symlink when the target is still inside the vault.
fn walk(root: &Path, rel: &Path, follow_final: bool) -> Result<PathBuf, Error> {
    let parts = normal_parts(rel)?;
    let root = fs::canonicalize(root)?;
    let mut current = root.clone();
    for (i, part) in parts.iter().enumerate() {
        let is_final = i + 1 == parts.len();
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if is_final && !follow_final {
                    return Ok(current);
                }
                let target = fs::canonicalize(&current)
                    .map_err(|_| Error::OutsideVault(rel.display().to_string()))?;
                if !target.starts_with(&root) {
                    return Err(Error::OutsideVault(rel.display().to_string()));
                }
                current = target;
            }
            Ok(meta) => {
                if !is_final && !meta.is_dir() {
                    return Err(Error::InvalidEntryName(rel.display().to_string()));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                for rest in &parts[i + 1..] {
                    current.push(rest);
                }
                return Ok(current);
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(current)
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

fn read_nofollow(path: &Path, max_bytes: u64) -> Result<Vec<u8>, Error> {
    read_limited(path, max_bytes, false)
}

fn read_limited(path: &Path, max_bytes: u64, prefix_ok: bool) -> Result<Vec<u8>, Error> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(Error::OutsideVault(path.display().to_string()));
    }
    if !prefix_ok && meta.len() > max_bytes {
        return Err(Error::TooLarge(path.to_path_buf()));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW);
    }
    let file = opts.open(path)?;
    let mut buf = Vec::new();
    file.take(max_bytes).read_to_end(&mut buf)?;
    Ok(buf)
}

fn write_nofollow(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(Error::OutsideVault(path.display().to_string()));
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = temp_sibling(path)?;
    let write_result = (|| -> Result<(), Error> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(O_NOFOLLOW);
            opts.mode(0o644);
        }
        let mut file = opts.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Ok(meta) = fs::symlink_metadata(path) {
            if !meta.file_type().is_symlink() {
                fs::set_permissions(&temp, meta.permissions())?;
            }
        }
        if take_replace_failure() {
            return Err(Error::Io(std::io::Error::other("injected replace failure")));
        }
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_result
}

fn temp_sibling(path: &Path) -> Result<PathBuf, Error> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let pid = std::process::id();
    for n in 0..100 {
        let name = if n == 0 {
            format!(".{file_name}.ddvault-tmp-{pid}")
        } else {
            format!(".{file_name}.ddvault-tmp-{pid}-{n}")
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(Error::Io(std::io::Error::other("no temporary name")))
}

pub fn rel_from_root(root: &Path, abs: &Path) -> PathBuf {
    abs.strip_prefix(root)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| abs.to_path_buf())
}

/// Path to create for a missing `[[target]]`, relative to the vault root.
pub fn wikilink_new_rel(current: Option<&Path>, dst: &str) -> Result<PathBuf, Error> {
    let dst = dst.trim().trim_start_matches('/');
    let stem = dst.strip_suffix(".md").unwrap_or(dst).trim();
    if stem.is_empty() {
        return Err(Error::InvalidEntryName(dst.to_string()));
    }
    let file = if dst.ends_with(".md") {
        PathBuf::from(dst)
    } else {
        PathBuf::from(format!("{stem}.md"))
    };
    if file.is_absolute()
        || file.components().any(|c| {
            matches!(
                c,
                Component::Prefix(_) | Component::RootDir | Component::ParentDir
            )
        })
    {
        return Err(Error::InvalidEntryName(dst.to_string()));
    }
    if file.components().count() > 1 {
        if file.starts_with("notes") || file.starts_with("assets") {
            Ok(file)
        } else {
            Ok(PathBuf::from("notes").join(file))
        }
    } else {
        let parent = current
            .and_then(|p| p.parent())
            .unwrap_or_else(|| Path::new("notes"));
        Ok(parent.join(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn wikilink_new_rel_sibling_nested_and_rejects() {
        let cur = Path::new("notes/hello.md");
        assert_eq!(
            wikilink_new_rel(Some(cur), "World").unwrap(),
            PathBuf::from("notes/World.md")
        );
        assert_eq!(
            wikilink_new_rel(Some(cur), "projects/Thing").unwrap(),
            PathBuf::from("notes/projects/Thing.md")
        );
        assert_eq!(
            wikilink_new_rel(None, "Inbox").unwrap(),
            PathBuf::from("notes/Inbox.md")
        );
        assert_eq!(
            wikilink_new_rel(Some(cur), "assets/pic.md").unwrap(),
            PathBuf::from("assets/pic.md")
        );
        assert!(wikilink_new_rel(Some(cur), "../escape").is_err());
        assert!(wikilink_new_rel(Some(cur), "").is_err());
    }

    #[test]
    fn notes_file_rel_lands_under_notes() {
        assert_eq!(
            notes_file_rel("Hello").unwrap(),
            PathBuf::from("notes/Hello.md")
        );
        assert_eq!(
            notes_file_rel(" Hello.md ").unwrap(),
            PathBuf::from("notes/Hello.md")
        );
        assert!(notes_file_rel("").is_err());
        assert!(notes_file_rel("a/b").is_err());
        assert!(notes_file_rel("folder/").is_err());
    }

    #[test]
    fn confined_path_rejects_parent_absolute_and_symlink_escape() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/inside.md"), "inside\n").unwrap();
        let outside = dir.path().join("outside.md");
        fs::write(&outside, "secret\n").unwrap();

        assert!(matches!(
            confined_path(&root, Path::new("../outside.md")),
            Err(Error::InvalidEntryName(_))
        ));
        assert!(matches!(
            confined_path(&root, Path::new("/etc/passwd")),
            Err(Error::InvalidEntryName(_))
        ));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("notes/leak.md")).unwrap();
            std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
            assert!(matches!(
                confined_path(&root, Path::new("notes/leak.md")),
                Err(Error::OutsideVault(_))
            ));
            assert!(matches!(
                write_vault_file(&root, Path::new("out/pwned.md"), b"x"),
                Err(Error::OutsideVault(_))
            ));
            assert!(!dir.path().join("pwned.md").exists());
            assert!(matches!(
                read_vault_text(&root, Path::new("notes/leak.md"), 1000),
                Err(Error::OutsideVault(_))
            ));

            std::os::unix::fs::symlink(root.join("notes/inside.md"), root.join("notes/alias.md"))
                .unwrap();
            let text = read_vault_text(&root, Path::new("notes/alias.md"), 1000).unwrap();
            assert_eq!(text, "inside\n");
            write_vault_file(&root, Path::new("notes/alias.md"), b"updated\n").unwrap();
            assert_eq!(
                fs::read_to_string(root.join("notes/inside.md")).unwrap(),
                "updated\n"
            );
            assert!(matches!(
                write_vault_nofollow(&root, Path::new("notes/leak.md"), b"pwned\n"),
                Err(Error::OutsideVault(_))
            ));
            assert_eq!(fs::read_to_string(&outside).unwrap(), "secret\n");
            write_vault_nofollow(&root, Path::new("notes/fresh.md"), b"fresh\n").unwrap();
            assert_eq!(
                fs::read_to_string(root.join("notes/fresh.md")).unwrap(),
                "fresh\n"
            );
        }
    }

    #[test]
    fn a_failed_replace_keeps_the_original_bytes() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path();
        fs::create_dir_all(root.join("notes")).unwrap();
        let rel = Path::new("notes/hello.md");
        write_vault_file(root, rel, b"original\n").unwrap();
        fail_next_replace();
        let err = write_vault_file(root, rel, b"partial\n").unwrap_err();
        assert!(err.to_string().contains("injected"));
        assert_eq!(fs::read(root.join(rel)).unwrap(), b"original\n");
        assert!(fs::read_dir(root.join("notes"))
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().contains("ddvault-tmp")));
        write_vault_file(root, rel, b"saved\n").unwrap();
        assert_eq!(fs::read(root.join(rel)).unwrap(), b"saved\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_rewrite_keeps_the_existing_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path();
        let rel = Path::new("note.md");
        write_vault_file(root, rel, b"one\n").unwrap();
        let path = root.join(rel);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write_vault_file(root, rel, b"two\n").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        assert_eq!(fs::read(&path).unwrap(), b"two\n");
    }

    #[test]
    fn trash_restores_a_nested_folder_without_clobbering_newer_files() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path();
        let meta = root.join("meta");
        fs::create_dir_all(root.join("notes/projects")).unwrap();
        fs::write(root.join("notes/projects/a.md"), "old a\n").unwrap();
        fs::write(root.join("notes/projects/b.md"), "old b\n").unwrap();
        let bucket = trash_entry(root, &meta, Path::new("notes/projects")).unwrap();
        assert!(!root.join("notes/projects").exists());
        fs::create_dir_all(root.join("notes/projects")).unwrap();
        let newer = root.join("notes/projects/a.md");
        fs::write(&newer, "newer a\n").unwrap();
        let file = fs::File::options().write(true).open(&newer).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(120))
            .unwrap();
        let report = restore_trash(root, &bucket).unwrap();
        assert_eq!(fs::read_to_string(&newer).unwrap(), "newer a\n");
        assert_eq!(
            fs::read_to_string(root.join("notes/projects/b.md")).unwrap(),
            "old b\n"
        );
        assert_eq!(report.skipped, 1);
        assert_eq!(report.restored, 1);
    }

    #[test]
    fn remap_moved_path_keeps_descendants() {
        let from = Path::new("notes/projects");
        let to = Path::new("notes/work");
        assert_eq!(
            remap_moved_path(Path::new("notes/projects/Plan.md"), from, to).unwrap(),
            PathBuf::from("notes/work/Plan.md")
        );
        assert_eq!(
            remap_moved_path(from, from, to).unwrap(),
            PathBuf::from("notes/work")
        );
        assert!(remap_moved_path(Path::new("notes/projects-old/Plan.md"), from, to).is_none());
    }
}
