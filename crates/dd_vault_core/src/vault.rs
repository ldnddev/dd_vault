use std::fs;
use std::path::{Path, PathBuf};

use crate::config::VaultConfig;
use crate::paths::{is_metadata_dirname, metadata_dir};
use crate::Error;

pub const GITIGNORE: &str = "\
.dd_vault-*/
*.db
*.db-wal
*.db-shm
.dd_vault-cache/
.DS_Store
";

pub const DEFAULT_VAULT_CONFIG: &str = "\
# Per-vault settings. Colors live in dd_vault_theme.yml, not here.
preview = true
wrap = true
daily_note_path = \"notes/daily\"
# create_default_dirs = false
# frontmatter_tags_only = false
# When true, inline #tags are ignored. Frontmatter tags are always kept.
# Omitted or true: init, open, and reindex create notes/ and assets/.
# False: leave the tree alone (used when adopting a folder that already has Markdown).
# :daily creates daily_note_path (default notes/daily) on first use if it is missing.
# Pasting an image creates assets/ on first use if it is missing.
# Extra pre-commit secret needles (substrings), on top of ghp_ / github_pat_ / AKIA.
# secret_patterns = []
";

/// Written the first time a folder that already has Markdown is opened.
/// `create_default_dirs` stays true for a new empty vault and for any config
/// that omits the key, so existing vaults still get `notes/` and `assets/`.
pub const ADOPT_VAULT_CONFIG: &str = "\
# Per-vault settings. Colors live in dd_vault_theme.yml, not here.
preview = true
wrap = true
daily_note_path = \"notes/daily\"
# This folder already had Markdown, so open/init/reindex do not add notes/ or assets/.
# Set true to recreate those two folders. :daily and image paste still create
# their own directory the first time they are used.
create_default_dirs = false
# frontmatter_tags_only = false
# When true, inline #tags are ignored. Frontmatter tags are always kept.
# Extra pre-commit secret needles (substrings), on top of ghp_ / github_pat_ / AKIA.
# secret_patterns = []
";

/// An opened vault on disk. Files in `root` are the source of truth;
/// `meta_dir` holds derived cache and config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vault {
    pub name: String,
    pub root: PathBuf,
    pub meta_dir: PathBuf,
}

impl Vault {
    pub fn header_label(&self) -> String {
        format!(" vault:{} ", self.name)
    }
}

pub fn vault_name_from_root(root: &Path) -> Result<String, Error> {
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::InvalidName(root.display().to_string()))?;
    validate_name(name)?;
    Ok(name.to_string())
}

pub fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(Error::InvalidName(name.to_string()));
    }
    Ok(())
}

/// Create a vault (or ensure an existing one). Does not register it.
///
/// A new empty folder gets `notes/`, `notes/daily/`, `notes/projects/`, and
/// `assets/`. A folder that already has Markdown outside `notes/` gets only
/// `.dd_vault-<name>/`.
pub fn init(path: &Path) -> Result<Vault, Error> {
    if path.exists() && !path.is_dir() {
        return Err(Error::NotDirectory(path.to_path_buf()));
    }
    fs::create_dir_all(path)?;
    prepare(path)
}

/// Open a folder as a vault.
///
/// A folder that already has `.dd_vault-<name>/` opens as before. A folder
/// that already has Markdown outside `notes/` is adopted in place: this
/// creates only `.dd_vault-<name>/` and does not add `notes/` or `assets/`.
/// An empty folder is not a vault yet; `init` scaffolds that. Does not create
/// `path` when it is absent.
pub fn open(path: &Path) -> Result<Vault, Error> {
    if !path.exists() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    if !path.is_dir() {
        return Err(Error::NotDirectory(path.to_path_buf()));
    }
    let root = fs::canonicalize(path)?;
    let name = vault_name_from_root(&root)?;
    if let Some(meta) = find_metadata_dir(&root)? {
        ensure_layout(&root, &meta)?;
        return Ok(Vault {
            name,
            root,
            meta_dir: meta,
        });
    }
    if !has_markdown_outside_notes(&root) {
        return Err(Error::NotAVault(root));
    }
    let meta = metadata_dir(&root, &name);
    ensure_layout(&root, &meta)?;
    Ok(Vault {
        name,
        root,
        meta_dir: meta,
    })
}

fn prepare(path: &Path) -> Result<Vault, Error> {
    let root = fs::canonicalize(path)?;
    let name = vault_name_from_root(&root)?;
    let meta = match find_metadata_dir(&root)? {
        Some(existing) => existing,
        None => metadata_dir(&root, &name),
    };
    // Seed `notes/daily` and `notes/projects` only for a new scaffolded vault.
    // A later init, open, or reindex must leave a deleted folder deleted.
    let fresh = !meta.exists();
    ensure_layout(&root, &meta)?;
    if fresh && VaultConfig::load(&meta).create_default_dirs {
        seed_note_folders(&root)?;
    }
    Ok(Vault {
        name,
        root,
        meta_dir: meta,
    })
}

pub fn find_metadata_dir(root: &Path) -> Result<Option<PathBuf>, Error> {
    let mut found = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let fname = entry.file_name();
        let name = fname.to_string_lossy();
        if is_metadata_dirname(&name) {
            found.push(entry.path());
        }
    }
    match found.len() {
        0 => Ok(None),
        1 => Ok(found.pop()),
        _ => Err(Error::Ambiguous(root.to_path_buf())),
    }
}

pub fn ensure_layout(root: &Path, meta: &Path) -> Result<(), Error> {
    fs::create_dir_all(meta)?;
    for rel in [
        "cache",
        "cache/preview",
        "cache/mermaid",
        "cache/dbml",
        "sync",
        "logs",
    ] {
        fs::create_dir_all(meta.join(rel))?;
    }
    let config = meta.join("config.toml");
    if !config.exists() {
        let body = if has_markdown_outside_notes(root) {
            ADOPT_VAULT_CONFIG
        } else {
            DEFAULT_VAULT_CONFIG
        };
        fs::write(&config, body)?;
    }
    // Subfolders of `notes` are the user's. Recreating `notes/` and `assets/`
    // is the default so an existing vault keeps them. `create_default_dirs =
    // false` (set automatically when adopting a Markdown folder, or by hand)
    // leaves a missing folder missing. `:daily` and image paste create their
    // own directory on first use.
    if VaultConfig::load(meta).create_default_dirs {
        for rel in ["notes", "assets"] {
            fs::create_dir_all(root.join(rel))?;
        }
    }
    let gitignore = root.join(".gitignore");
    if !gitignore.exists() {
        fs::write(&gitignore, GITIGNORE)?;
    }
    Ok(())
}

/// True when the folder already holds Markdown that `init` did not put under
/// `notes/`. Those trees are adopted in place.
fn has_markdown_outside_notes(root: &Path) -> bool {
    fn walk(dir: &Path, root: &Path) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if dir == root && name == "notes" {
                continue;
            }
            if is_metadata_dirname(&name) || name == ".git" {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if walk(&entry.path(), root) {
                    return true;
                }
            } else if ft.is_file() && name.ends_with(".md") {
                return true;
            }
        }
        false
    }
    walk(root, root)
}

fn seed_note_folders(root: &Path) -> Result<(), Error> {
    for rel in ["notes/daily", "notes/projects"] {
        fs::create_dir_all(root.join(rel))?;
    }
    Ok(())
}
