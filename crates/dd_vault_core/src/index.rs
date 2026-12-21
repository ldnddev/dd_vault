//! SQLite derived cache + FTS5.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::config::VaultConfig;
use crate::fs_ops::{confined_path, read_prefix_nofollow};
use crate::parse::{parse_note_with, suffix_note_match, LinkKind, ParseOptions, ParsedNote};
use crate::skip::skip_entry_name;
use crate::{Error, Vault};

const SCHEMA_VERSION: i64 = 2;
const FTS_MAX_BYTES: u64 = 5 * 1024 * 1024;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
  version INTEGER PRIMARY KEY
);
CREATE TABLE IF NOT EXISTS files (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  mtime INTEGER NOT NULL,
  size INTEGER NOT NULL,
  hash TEXT NOT NULL,
  kind TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS notes (
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  frontmatter_json TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS aliases (
  note_id INTEGER NOT NULL REFERENCES notes(file_id) ON DELETE CASCADE,
  alias TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tags (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  parent_id INTEGER REFERENCES tags(id)
);
CREATE TABLE IF NOT EXISTS note_tags (
  note_id INTEGER NOT NULL REFERENCES notes(file_id) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (note_id, tag_id)
);
CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY,
  src_note_id INTEGER NOT NULL REFERENCES notes(file_id) ON DELETE CASCADE,
  dst_raw TEXT NOT NULL,
  dst_note_id INTEGER REFERENCES notes(file_id),
  dst_heading TEXT,
  kind TEXT NOT NULL,
  src_line INTEGER
);
CREATE TABLE IF NOT EXISTS headings (
  id INTEGER PRIMARY KEY,
  note_id INTEGER NOT NULL REFERENCES notes(file_id) ON DELETE CASCADE,
  level INTEGER NOT NULL,
  text TEXT NOT NULL,
  line INTEGER NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS fts_notes USING fts5(
  title, aliases, body, note_id UNINDEXED
);
"#;

#[derive(Debug)]
pub struct Index {
    conn: Connection,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub path: String,
    pub title: String,
    pub snippet: Option<String>,
    pub heading: Option<String>,
    /// Char offset into the full file. `None` when the row is only a filename.
    pub at: Option<usize>,
}

/// A resolved link pointing at one note. Ambiguous links are not included:
/// the index stores them with a null target, same as a missing note, so they
/// are not a backlink of every candidate. Embeds are included (`kind` is
/// `embed`). `line` is 1-based in the source file, or 0 when an older index
/// has not been rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    pub src_path: String,
    pub src_title: String,
    pub line: i32,
    pub kind: String,
    pub shown: String,
}

/// Unresolved links, ambiguous short names, and notes with no incoming link.
///
/// A link to an existing non-note file (an image, a PDF, and so on) is not
/// unresolved. Placeholder text such as `url` or `…` is unresolved, because
/// no file has that name. Ambiguous links are decided again here: the table
/// stores them the same way as missing links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkHealth {
    pub unresolved: Vec<HealthItem>,
    pub ambiguous: Vec<HealthItem>,
    pub orphans: Vec<HealthItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthItem {
    pub path: String,
    pub line: i32,
    pub shown: String,
    pub detail: String,
}

/// Notes and merged note-to-note edges. Repeated links between the same pair
/// are one edge with `count`. A note linking to itself is omitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphNode {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub src: String,
    pub dst: String,
    pub count: u32,
}

/// One row of the terminal link map. An empty `path` is a heading or a link
/// that does not open a note (missing or ambiguous).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapRow {
    pub path: String,
    pub label: String,
}

/// A resolved or unresolved link in the link map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapLink {
    pub path: String,
    pub title: String,
    pub line: i32,
    pub kind: String,
}

impl LinkHealth {
    pub fn is_clean(&self) -> bool {
        self.unresolved.is_empty() && self.ambiguous.is_empty() && self.orphans.is_empty()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "unresolved: {}\nambiguous: {}\norphans: {}\n",
            self.unresolved.len(),
            self.ambiguous.len(),
            self.orphans.len()
        ));
        for item in &self.unresolved {
            out.push_str(&format!(
                "unresolved\t{}\t{}\t{}\n",
                item.path, item.line, item.shown
            ));
        }
        for item in &self.ambiguous {
            out.push_str(&format!(
                "ambiguous\t{}\t{}\t{}\t{}\n",
                item.path, item.line, item.shown, item.detail
            ));
        }
        for item in &self.orphans {
            out.push_str(&format!("orphan\t{}\n", item.path));
        }
        out
    }
}

impl Backlink {
    /// One column of the backlinks list: line and link kind.
    pub fn detail(&self) -> String {
        let word = match self.kind.as_str() {
            "embed" => "embed",
            "md" => "markdown",
            _ => "wikilink",
        };
        if self.line > 0 {
            format!("line {} · {word}", self.line)
        } else {
            word.to_string()
        }
    }
}

/// One vault note, several notes that share a short name, or no note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedLink {
    Exact(String),
    Ambiguous(Vec<FileHit>),
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReindexReport {
    pub markdown_files: usize,
    pub other_files: usize,
    pub notes_indexed: usize,
}

impl Index {
    pub fn open(meta_dir: &Path) -> Result<Self, Error> {
        fs::create_dir_all(meta_dir)?;
        let path = meta_dir.join("index.db");
        let conn = Connection::open(&path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        let version: Option<i64> = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .optional()?
            .flatten();
        if version.unwrap_or(0) < SCHEMA_VERSION {
            migrate_links_line(&conn)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version) VALUES (?1)",
                params![SCHEMA_VERSION],
            )?;
        }
        Ok(Self { conn, path })
    }

    fn open_memory() -> Result<Self, Error> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        conn.execute(
            "INSERT INTO schema_migrations (version) VALUES (?1)",
            params![SCHEMA_VERSION],
        )?;
        Ok(Self {
            conn,
            path: PathBuf::from(":memory:"),
        })
    }

    pub fn rebuild(vault: &Vault) -> Result<ReindexReport, Error> {
        crate::vault::ensure_layout(&vault.root, &vault.meta_dir)?;
        let idx = Self::open(&vault.meta_dir)?;
        let inline_tags = !VaultConfig::load(&vault.meta_dir).frontmatter_tags_only;
        // Walk first so a read error never deletes the published index.
        let mut files = Vec::new();
        collect_files(&vault.root, &vault.root, &mut files)?;
        idx.conn.execute_batch("BEGIN IMMEDIATE;")?;
        let built = idx.publish_rebuild(&files, inline_tags);
        match built {
            Ok(report) => match idx.conn.execute_batch("COMMIT;") {
                Ok(()) => Ok(report),
                Err(err) => {
                    let _ = idx.conn.execute_batch("ROLLBACK;");
                    Err(err.into())
                }
            },
            Err(err) => {
                let _ = idx.conn.execute_batch("ROLLBACK;");
                Err(err)
            }
        }
    }

    fn publish_rebuild(&self, files: &[Walked], inline_tags: bool) -> Result<ReindexReport, Error> {
        self.conn.execute_batch(
            "DELETE FROM fts_notes;
             DELETE FROM headings;
             DELETE FROM links;
             DELETE FROM note_tags;
             DELETE FROM aliases;
             DELETE FROM notes;
             DELETE FROM files;",
        )?;
        #[cfg(test)]
        fire_rebuild_probe(&self.path);
        let mut report = ReindexReport {
            markdown_files: 0,
            other_files: 0,
            notes_indexed: 0,
        };
        for f in files {
            let kind = file_kind(&f.rel);
            if kind == "note" {
                report.markdown_files += 1;
            } else {
                report.other_files += 1;
            }
            self.conn.execute(
                "INSERT INTO files (path, mtime, size, hash, kind) VALUES (?1,?2,?3,?4,?5)",
                params![
                    f.rel.to_string_lossy(),
                    f.mtime as i64,
                    f.size as i64,
                    f.hash,
                    kind
                ],
            )?;
            let file_id = self.conn.last_insert_rowid();
            if kind == "note" && f.size <= FTS_MAX_BYTES {
                if let Ok(bytes) = read_prefix_nofollow(&f.abs, FTS_MAX_BYTES) {
                    if let Ok(src) = String::from_utf8(bytes) {
                        let parsed = parse_note_with(&f.rel, &src, ParseOptions { inline_tags });
                        self.insert_note(file_id, &parsed)?;
                        report.notes_indexed += 1;
                    }
                }
            }
        }
        self.resolve_links()?;
        Ok(report)
    }

    fn insert_note(&self, file_id: i64, parsed: &ParsedNote) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO notes (file_id, title, frontmatter_json) VALUES (?1,?2,?3)",
            params![file_id, parsed.title, parsed.frontmatter_json],
        )?;
        for alias in &parsed.aliases {
            self.conn.execute(
                "INSERT INTO aliases (note_id, alias) VALUES (?1,?2)",
                params![file_id, alias],
            )?;
        }
        for tag in &parsed.tags {
            self.ensure_tag(tag)?;
            let tag_id: i64 =
                self.conn
                    .query_row("SELECT id FROM tags WHERE name = ?1", params![tag], |r| {
                        r.get(0)
                    })?;
            self.conn.execute(
                "INSERT OR IGNORE INTO note_tags (note_id, tag_id) VALUES (?1,?2)",
                params![file_id, tag_id],
            )?;
        }
        for h in &parsed.headings {
            self.conn.execute(
                "INSERT INTO headings (note_id, level, text, line) VALUES (?1,?2,?3,?4)",
                params![file_id, h.level, h.text, h.line],
            )?;
        }
        for l in &parsed.links {
            let kind = match l.kind {
                LinkKind::Wiki => "wiki",
                LinkKind::Md => "md",
                LinkKind::Embed => "embed",
                LinkKind::Url => continue,
            };
            self.conn.execute(
                "INSERT INTO links (src_note_id, dst_raw, dst_heading, kind, src_line) VALUES (?1,?2,?3,?4,?5)",
                params![file_id, l.dst_raw, l.dst_heading, kind, l.line],
            )?;
        }
        let aliases = parsed.aliases.join(" ");
        self.conn.execute(
            "INSERT INTO fts_notes (title, aliases, body, note_id) VALUES (?1,?2,?3,?4)",
            params![parsed.title, aliases, parsed.body, file_id],
        )?;
        Ok(())
    }

    fn ensure_tag(&self, name: &str) -> Result<(), Error> {
        let parent = name.rsplit_once('/').map(|(p, _)| p);
        let parent_id = if let Some(p) = parent {
            self.ensure_tag(p)?;
            Some(
                self.conn
                    .query_row("SELECT id FROM tags WHERE name = ?1", params![p], |r| {
                        r.get::<_, i64>(0)
                    })?,
            )
        } else {
            None
        };
        self.conn.execute(
            "INSERT OR IGNORE INTO tags (name, parent_id) VALUES (?1,?2)",
            params![name, parent_id],
        )?;
        Ok(())
    }

    fn resolve_links(&self) -> Result<(), Error> {
        let rows: Vec<(i64, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT l.id, f.path, l.dst_raw
                 FROM links l
                 JOIN files f ON f.id = l.src_note_id",
            )?;
            let collected = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            collected
        };
        for (id, src, raw) in rows {
            let ResolvedLink::Exact(path) = self.resolve_link(&raw, Some(Path::new(&src)))? else {
                continue;
            };
            let note_id: Option<i64> = self
                .conn
                .query_row("SELECT id FROM files WHERE path = ?1", params![path], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(note_id) = note_id {
                self.conn.execute(
                    "UPDATE links SET dst_note_id = ?1 WHERE id = ?2",
                    params![note_id, id],
                )?;
            }
        }
        Ok(())
    }

    /// Resolve `raw` from `from` (a vault-relative source note).
    ///
    /// An exact path wins over a title. A relative path is resolved from the
    /// source folder. A short name that matches more than one note stays
    /// ambiguous instead of returning an arbitrary row.
    pub fn resolve_link(&self, raw: &str, from: Option<&Path>) -> Result<ResolvedLink, Error> {
        let dst = link_target(raw);
        if dst.is_empty() {
            return Ok(ResolvedLink::Missing);
        }
        for path in exact_candidates(dst, from) {
            if let Some(found) = self.note_at_path(&path)? {
                return Ok(ResolvedLink::Exact(found));
            }
        }
        if dst.contains('/') || dst.contains('\\') {
            return self.resolve_path_suffix(dst);
        }
        self.resolve_short_name(dst)
    }

    /// Partial path after exact and relative candidates miss.
    /// One whole-folder suffix match resolves. Several stay ambiguous.
    fn resolve_path_suffix(&self, dst: &str) -> Result<ResolvedLink, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, n.title FROM notes n
             JOIN files f ON f.id = n.file_id
             ORDER BY f.path",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let matched = rows
            .into_iter()
            .filter(|(path, _)| suffix_note_match(path, dst))
            .collect();
        Ok(hits_from_rows(matched))
    }

    fn note_at_path(&self, path: &str) -> Result<Option<String>, Error> {
        let found = self
            .conn
            .query_row(
                "SELECT path FROM files WHERE path = ?1 AND kind = 'note'",
                params![path],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    fn resolve_short_name(&self, dst: &str) -> Result<ResolvedLink, Error> {
        let stem = Path::new(dst)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(dst);
        let filename = if dst.contains('.') {
            dst.to_string()
        } else {
            format!("{stem}.md")
        };
        let notes_path = format!("notes/{filename}");
        let glob = format!("*/{}", glob_literal(&filename));
        let rows: Vec<(String, String)> = if dst.contains('.') {
            let mut stmt = self.conn.prepare(
                "SELECT f.path, n.title FROM notes n
                 JOIN files f ON f.id = n.file_id
                 WHERE f.path = ?1 OR f.path = ?2 OR f.path GLOB ?3
                 ORDER BY f.path",
            )?;
            let collected = stmt
                .query_map(params![filename, notes_path, glob], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            collected
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT f.path, n.title FROM notes n
                 JOIN files f ON f.id = n.file_id
                 WHERE n.title = ?1
                    OR EXISTS (
                        SELECT 1 FROM aliases a
                        WHERE a.note_id = n.file_id AND a.alias = ?1
                    )
                    OR f.path = ?2
                    OR f.path = ?3
                    OR f.path GLOB ?4
                 ORDER BY f.path",
            )?;
            let collected = stmt
                .query_map(params![dst, filename, notes_path, glob], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            collected
        };
        Ok(hits_from_rows(rows))
    }

    /// Resolve a `[[target]]` (or markdown path) to one vault-relative file.
    ///
    /// Ambiguous short names return `None` so a caller can offer a chooser
    /// through [`Self::resolve_link`].
    pub fn resolve_wikilink(&self, raw: &str) -> Result<Option<String>, Error> {
        Ok(match self.resolve_link(raw, None)? {
            ResolvedLink::Exact(path) => Some(path),
            ResolvedLink::Ambiguous(_) | ResolvedLink::Missing => None,
        })
    }

    /// Every note, plus one edge per distinct resolved note-to-note link.
    pub fn note_graph(&self) -> Result<NoteGraph, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, n.title FROM notes n
             JOIN files f ON f.id = n.file_id
             ORDER BY f.path",
        )?;
        let notes: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut tag_stmt = self.conn.prepare(
            "SELECT f.path, t.name FROM note_tags nt
             JOIN tags t ON t.id = nt.tag_id
             JOIN files f ON f.id = nt.note_id
             ORDER BY f.path, t.name",
        )?;
        let tag_rows: Vec<(String, String)> = tag_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(tag_stmt);
        let mut tags_for: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (path, tag) in tag_rows {
            tags_for.entry(path).or_default().push(tag);
        }
        let nodes = notes
            .into_iter()
            .map(|(path, title)| {
                let folder = match path.rsplit_once('/') {
                    Some((dir, _)) => dir.to_string(),
                    None => String::new(),
                };
                let tags = tags_for.remove(&path).unwrap_or_default();
                GraphNode {
                    path,
                    title,
                    folder,
                    tags,
                }
            })
            .collect();
        let mut edge_stmt = self.conn.prepare(
            "SELECT src.path, dst.path, COUNT(*)
             FROM links l
             JOIN files src ON src.id = l.src_note_id
             JOIN files dst ON dst.id = l.dst_note_id
             WHERE src.path != dst.path
             GROUP BY src.path, dst.path
             ORDER BY src.path, dst.path",
        )?;
        let edges = edge_stmt
            .query_map([], |row| {
                let count: i64 = row.get(2)?;
                Ok(GraphEdge {
                    src: row.get(0)?,
                    dst: row.get(1)?,
                    count: count.max(0) as u32,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(NoteGraph { nodes, edges })
    }

    /// Outgoing links from `note_path`. Resolved notes keep a path. Missing and
    /// ambiguous targets stay in the list with an empty path.
    pub fn outgoing(&self, note_path: &str) -> Result<Vec<MapLink>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT l.dst_raw, COALESCE(l.src_line, 0), l.kind
             FROM links l
             JOIN files src ON src.id = l.src_note_id
             WHERE src.path = ?1
             ORDER BY COALESCE(l.src_line, 0), l.id",
        )?;
        let rows: Vec<(String, i32, String)> = stmt
            .query_map(params![note_path], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut links = Vec::new();
        for (raw, line, kind) in rows {
            match self.resolve_link(&raw, Some(Path::new(note_path)))? {
                ResolvedLink::Exact(path) => {
                    let title = self.note_title(&path)?.unwrap_or_else(|| path.clone());
                    links.push(MapLink {
                        path,
                        title,
                        line,
                        kind,
                    });
                }
                ResolvedLink::Ambiguous(_) => links.push(MapLink {
                    path: String::new(),
                    title: raw,
                    line,
                    kind: "ambiguous".into(),
                }),
                ResolvedLink::Missing => links.push(MapLink {
                    path: String::new(),
                    title: raw,
                    line,
                    kind: "missing".into(),
                }),
            }
        }
        Ok(links)
    }

    fn note_title(&self, path: &str) -> Result<Option<String>, Error> {
        let title = self
            .conn
            .query_row(
                "SELECT n.title FROM notes n
                 JOIN files f ON f.id = n.file_id
                 WHERE f.path = ?1",
                params![path],
                |row| row.get(0),
            )
            .optional()?;
        Ok(title)
    }

    /// Outgoing links and backlinks for `note_path`, as a two-level tree.
    pub fn link_map(&self, note_path: &str) -> Result<Vec<MapRow>, Error> {
        let outgoing = self.outgoing(note_path)?;
        let incoming: Vec<MapLink> = self
            .backlinks(note_path)?
            .into_iter()
            .map(|row| MapLink {
                path: row.src_path,
                title: row.src_title,
                line: row.line,
                kind: row.kind,
            })
            .collect();
        Ok(link_map_rows(&outgoing, &incoming))
    }

    /// Notes that link to `note_path`, including embeds.
    pub fn backlinks(&self, note_path: &str) -> Result<Vec<Backlink>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT src.path, n.title, COALESCE(l.src_line, 0), l.kind, l.dst_raw
             FROM links l
             JOIN files src ON src.id = l.src_note_id
             JOIN notes n ON n.file_id = src.id
             JOIN files dst ON dst.id = l.dst_note_id
             WHERE dst.path = ?1
             ORDER BY src.path, COALESCE(l.src_line, 0), l.id",
        )?;
        let rows = stmt
            .query_map(params![note_path], |row| {
                Ok(Backlink {
                    src_path: row.get(0)?,
                    src_title: row.get(1)?,
                    line: row.get(2)?,
                    kind: row.get(3)?,
                    shown: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Finder rows for [`Self::backlinks`]. `heading` stays empty so opening
    /// the row opens the source note, not a heading inside it.
    pub fn backlink_hits(&self, note_path: &str, query: &str) -> Result<Vec<FileHit>, Error> {
        let needle = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for row in self.backlinks(note_path)? {
            let blob = format!(
                "{} {} {} {}",
                row.src_title, row.src_path, row.kind, row.shown
            );
            if !needle.is_empty() && !blob.to_lowercase().contains(&needle) {
                continue;
            }
            let snippet = row.detail();
            hits.push(FileHit {
                path: row.src_path,
                title: row.src_title,
                snippet: Some(snippet),
                heading: None,
                at: None,
            });
        }
        Ok(hits)
    }

    pub fn search_files(&self, query: &str) -> Result<Vec<FileHit>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path,
                    COALESCE(n.title, f.path),
                    COALESCE((SELECT GROUP_CONCAT(a.alias, ' ') FROM aliases a WHERE a.note_id = n.file_id), '')
             FROM files f
             LEFT JOIN notes n ON n.file_id = f.id
             ORDER BY f.path",
        )?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(fuzzy_hits(&rows, query, 50))
    }

    pub fn search_content(&self, query: &str) -> Result<Vec<FileHit>, Error> {
        let Some(match_q) = fts_query(query) else {
            return self.filename_hits(query);
        };
        // FTS5 treats bound parameters as phrases, so prefix `*` must be in the SQL.
        let sql = format!(
            "SELECT f.path, n.title, snippet(fts_notes, 2, '«', '»', '…', 10)
             FROM fts_notes
             JOIN notes n ON n.file_id = fts_notes.note_id
             JOIN files f ON f.id = n.file_id
             WHERE fts_notes MATCH '{match_q}'
             LIMIT 80"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        if rows.is_empty() {
            return self.filename_hits(query);
        }
        let term = first_term(query);
        Ok(rows
            .into_iter()
            .take(50)
            .map(|(path, title, snippet)| self.content_hit(path, title, snippet, term.as_deref()))
            .collect())
    }

    fn filename_hits(&self, query: &str) -> Result<Vec<FileHit>, Error> {
        let mut hits = self.search_files(query)?;
        if first_term(query).is_some() {
            for hit in &mut hits {
                hit.snippet = Some("filename".to_string());
                hit.at = None;
            }
        }
        Ok(hits)
    }

    fn content_hit(
        &self,
        path: String,
        title: String,
        snippet: String,
        term: Option<&str>,
    ) -> FileHit {
        if snippet.contains('«') {
            FileHit {
                path: path.clone(),
                title,
                snippet: Some(collapse_snippet(&snippet)),
                heading: None,
                at: term.and_then(|term| self.term_at(&path, term)),
            }
        } else {
            FileHit {
                path,
                title,
                snippet: Some("filename".to_string()),
                heading: None,
                at: None,
            }
        }
    }

    /// Char index of `term` in the note on disk. The body index starts after frontmatter,
    /// so the caret uses the full file.
    fn term_at(&self, rel: &str, term: &str) -> Option<usize> {
        let root = self.path.parent()?.parent()?;
        let abs = confined_path(root, Path::new(rel)).ok()?;
        let bytes = read_prefix_nofollow(&abs, FTS_MAX_BYTES).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let lower = text.to_lowercase();
        let byte = lower.find(&term.to_lowercase())?;
        Some(lower[..byte].chars().count())
    }

    pub fn search_tags(&self, query: &str) -> Result<Vec<FileHit>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT f.path, n.title, t.name FROM note_tags nt
             JOIN tags t ON t.id = nt.tag_id
             JOIN notes n ON n.file_id = nt.note_id
             JOIN files f ON f.id = n.file_id
             ORDER BY t.name, f.path",
        )?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let pairs: Vec<(String, String, String)> = rows
            .iter()
            .map(|(p, title, tag)| (p.clone(), format!("{title}  #{tag}"), String::new()))
            .collect();
        Ok(fuzzy_hits(&pairs, query, 50))
    }

    pub fn search_wiki(&self, query: &str) -> Result<Vec<FileHit>, Error> {
        if let Some((note_q, heading_q)) = query.split_once('#') {
            let notes = self.search_files(note_q.trim())?;
            let mut out = Vec::new();
            for n in notes {
                let headings: Vec<String> = {
                    let mut stmt = self.conn.prepare(
                        "SELECT h.text FROM headings h
                         JOIN files f ON f.id = h.note_id
                         WHERE f.path = ?1",
                    )?;
                    let collected = stmt
                        .query_map(params![n.path], |r| r.get(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    collected
                };
                let hq = heading_q.trim();
                for text in headings {
                    if hq.is_empty() || text.to_lowercase().contains(&hq.to_lowercase()) {
                        out.push(FileHit {
                            path: n.path.clone(),
                            title: format!("{}#{}", n.title, text),
                            snippet: None,
                            heading: Some(text),
                            at: None,
                        });
                    }
                }
            }
            return Ok(out);
        }
        self.search_files(query)
    }
}

/// Read `root` and report link health. Does not create directories or files.
pub fn link_health(root: &Path) -> Result<LinkHealth, Error> {
    if !root.is_dir() {
        return Err(Error::NotDirectory(root.to_path_buf()));
    }
    let idx = Index::open_memory()?;
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    let present: HashSet<String> = files.iter().map(|file| rel_posix(&file.rel)).collect();
    idx.publish_rebuild(&files, true)?;
    let mut stmt = idx.conn.prepare(
        "SELECT f.path, l.dst_raw, COALESCE(l.src_line, 0), l.kind
         FROM links l
         JOIN files f ON f.id = l.src_note_id
         ORDER BY f.path, COALESCE(l.src_line, 0), l.id",
    )?;
    let rows: Vec<(String, String, i32, String)> = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut unresolved = Vec::new();
    let mut ambiguous = Vec::new();
    for (src, raw, line, _kind) in rows {
        match idx.resolve_link(&raw, Some(Path::new(&src)))? {
            ResolvedLink::Exact(_) => {}
            ResolvedLink::Ambiguous(hits) => {
                let names: Vec<_> = hits.into_iter().map(|hit| hit.path).collect();
                ambiguous.push(HealthItem {
                    path: src,
                    line,
                    shown: raw,
                    detail: names.join(", "),
                });
            }
            ResolvedLink::Missing => {
                if link_names_existing_file(&present, &raw, Path::new(&src)) {
                    continue;
                }
                unresolved.push(HealthItem {
                    path: src,
                    line,
                    shown: raw,
                    detail: String::new(),
                });
            }
        }
    }
    let mut orphans_stmt = idx.conn.prepare(
        "SELECT f.path, n.title FROM notes n
         JOIN files f ON f.id = n.file_id
         WHERE NOT EXISTS (
             SELECT 1 FROM links l WHERE l.dst_note_id = n.file_id
         )
         ORDER BY f.path",
    )?;
    let orphans = orphans_stmt
        .query_map([], |row| {
            Ok(HealthItem {
                path: row.get(0)?,
                line: 0,
                shown: row.get(1)?,
                detail: "no incoming links".into(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(LinkHealth {
        unresolved,
        ambiguous,
        orphans,
    })
}

fn rel_posix(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn link_names_existing_file(present: &HashSet<String>, raw: &str, from: &Path) -> bool {
    let dst = link_target(raw);
    exact_candidates(dst, Some(from))
        .into_iter()
        .any(|path| present.contains(&path))
}

pub fn link_map_rows(outgoing: &[MapLink], incoming: &[MapLink]) -> Vec<MapRow> {
    let mut rows = Vec::new();
    rows.push(MapRow {
        path: String::new(),
        label: "Outgoing".into(),
    });
    push_map_links(&mut rows, outgoing);
    rows.push(MapRow {
        path: String::new(),
        label: "Backlinks".into(),
    });
    push_map_links(&mut rows, incoming);
    rows
}

fn push_map_links(rows: &mut Vec<MapRow>, links: &[MapLink]) {
    if links.is_empty() {
        rows.push(MapRow {
            path: String::new(),
            label: "  (none)".into(),
        });
        return;
    }
    for link in links {
        let word = match link.kind.as_str() {
            "embed" => "embed",
            "md" => "markdown",
            "missing" => "missing",
            "ambiguous" => "ambiguous",
            _ => "wikilink",
        };
        let detail = if link.line > 0 {
            format!("line {} · {word}", link.line)
        } else {
            word.to_string()
        };
        rows.push(MapRow {
            path: link.path.clone(),
            label: format!("  {}  {detail}", link.title),
        });
    }
}

fn migrate_links_line(conn: &Connection) -> Result<(), Error> {
    let has: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('links') WHERE name = 'src_line'",
        [],
        |row| row.get(0),
    )?;
    if has == 0 {
        conn.execute("ALTER TABLE links ADD COLUMN src_line INTEGER", [])?;
    }
    Ok(())
}

fn link_target(raw: &str) -> &str {
    raw.split('#')
        .next()
        .unwrap_or(raw)
        .split('|')
        .next()
        .unwrap_or(raw)
        .trim()
}

fn exact_candidates(dst: &str, from: Option<&Path>) -> Vec<String> {
    let mut raws = vec![dst.to_string()];
    if let Some(from) = from {
        if let Some(parent) = from.parent() {
            if !parent.as_os_str().is_empty() {
                raws.push(parent.join(dst).to_string_lossy().replace('\\', "/"));
            }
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

fn push_unique(out: &mut Vec<String>, path: String) {
    if !out.iter().any(|have| have == &path) {
        out.push(path);
    }
}

/// Vault-relative path. A leading slash, or `..` that leaves the vault, is `None`.
fn normalize_rel(raw: &str) -> Option<String> {
    if raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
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

fn glob_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '*' | '?' | '[') {
            out.push('[');
            out.push(ch);
            out.push(']');
        } else {
            out.push(ch);
        }
    }
    out
}

fn hits_from_rows(rows: Vec<(String, String)>) -> ResolvedLink {
    let hits: Vec<FileHit> = rows
        .into_iter()
        .map(|(path, title)| FileHit {
            path,
            title,
            snippet: None,
            heading: None,
            at: None,
        })
        .collect();
    match hits.len() {
        0 => ResolvedLink::Missing,
        1 => ResolvedLink::Exact(hits[0].path.clone()),
        _ => ResolvedLink::Ambiguous(hits),
    }
}

#[cfg(test)]
thread_local! {
    static REBUILD_PROBE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn set_rebuild_probe(probe: Option<fn(&Path)>) {
    REBUILD_PROBE.with(|cell| cell.set(probe));
}

#[cfg(test)]
fn fire_rebuild_probe(path: &Path) {
    REBUILD_PROBE.with(|cell| {
        if let Some(probe) = cell.get() {
            probe(path);
        }
    });
}

struct Walked {
    rel: PathBuf,
    abs: PathBuf,
    size: u64,
    mtime: u64,
    hash: String,
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<Walked>) -> Result<(), Error> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        let ft = entry.file_type()?;
        if skip_entry_name(&name, ft.is_dir()) {
            continue;
        }
        if ft.is_dir() {
            collect_files(root, &path, out)?;
            continue;
        }
        let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        let abs = if ft.is_symlink() {
            match confined_path(root, &rel) {
                Ok(canon) if canon.is_file() => canon,
                _ => continue,
            }
        } else {
            path
        };
        let Ok(meta) = fs::symlink_metadata(&abs) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let hash = hash_file(&abs, size)?;
        out.push(Walked {
            rel,
            abs,
            size,
            mtime,
            hash,
        });
    }
    Ok(())
}

fn hash_file(path: &Path, size: u64) -> Result<String, Error> {
    if size > FTS_MAX_BYTES {
        return Ok(format!("size:{size}"));
    }
    let bytes = match read_prefix_nofollow(path, FTS_MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(Error::OutsideVault(_)) => return Ok(format!("size:{size}")),
        Err(err) => return Err(err),
    };
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hex::encode(h.finalize()))
}

fn file_kind(rel: &Path) -> &'static str {
    let name = rel.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name.ends_with(".md") {
        "note"
    } else if rel.components().any(|c| c.as_os_str() == "assets")
        || name.ends_with(".png")
        || name.ends_with(".jpg")
        || name.ends_with(".jpeg")
        || name.ends_with(".gif")
        || name.ends_with(".webp")
        || name.ends_with(".svg")
    {
        "asset"
    } else {
        "other"
    }
}

fn first_term(q: &str) -> Option<String> {
    q.split_whitespace()
        .map(|term| {
            term.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '/')
                .collect::<String>()
        })
        .find(|term| !term.is_empty())
        .map(|term| term.to_lowercase())
}

/// One space between words. Match markers stay so the row can bold them.
pub fn collapse_snippet(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                space = true;
            }
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(ch);
    }
    out
}

/// Split `«match»` markers into `(text, highlighted)` parts.
pub fn marked_parts(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut marked = false;
    for ch in text.chars() {
        match ch {
            '«' => {
                if !buf.is_empty() {
                    out.push((std::mem::take(&mut buf), marked));
                }
                marked = true;
            }
            '»' => {
                if !buf.is_empty() {
                    out.push((std::mem::take(&mut buf), true));
                }
                marked = false;
            }
            other => buf.push(other),
        }
    }
    if !buf.is_empty() {
        out.push((buf, marked));
    }
    out
}

fn fts_query(q: &str) -> Option<String> {
    let terms: Vec<String> = q
        .split_whitespace()
        .map(|t| {
            t.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '/')
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("{t}*"))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

fn fuzzy_hits(rows: &[(String, String, String)], query: &str, limit: usize) -> Vec<FileHit> {
    if query.trim().is_empty() {
        return rows
            .iter()
            .take(limit)
            .map(|(p, t, _)| FileHit {
                path: p.clone(),
                title: t.clone(),
                snippet: None,
                heading: None,
                at: None,
            })
            .collect();
    }
    let mut matcher = nucleo_matcher::Matcher::new(nucleo_matcher::Config::DEFAULT);
    let mut needle_buf = Vec::new();
    let needle = nucleo_matcher::Utf32Str::new(query, &mut needle_buf);
    let mut scored: Vec<(u16, &str, &str)> = Vec::new();
    let mut hay_buf = Vec::new();
    for (path, title, extra) in rows {
        let blob = format!("{title} {path} {extra}");
        hay_buf.clear();
        let hay = nucleo_matcher::Utf32Str::new(&blob, &mut hay_buf);
        if let Some(score) = matcher.fuzzy_match(hay, needle) {
            scored.push((score, path.as_str(), title.as_str()));
        }
    }
    scored.sort_by_key(|b| std::cmp::Reverse(b.0));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, p, t)| FileHit {
            path: p.to_string(),
            title: t.to_string(),
            snippet: None,
            heading: None,
            at: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::init;

    #[test]
    fn rebuild_indexes_note_and_fts() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(
            root.join("notes/hello.md"),
            "---\ntitle: Hello\ntags: [inbox]\n---\n# Hello\n\nUniqueFTSToken here.\n",
        )
        .expect("write");
        let report = Index::rebuild(&vault).expect("rebuild");
        assert_eq!(report.notes_indexed, 1);
        let idx = Index::open(&vault.meta_dir).expect("open");
        let hits = idx.search_content("UniqueFTSToken").expect("search");
        assert!(hits.iter().any(|h| h.path.contains("hello.md")), "{hits:?}");
        let files = idx.search_files("hello").expect("files");
        assert!(files.iter().any(|h| h.path.contains("hello.md")));
        let tags = idx.search_tags("inbox").expect("tags");
        assert!(tags.iter().any(|h| h.path.contains("hello.md")));
    }

    #[test]
    fn content_search_marks_the_match_and_labels_a_filename() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        let mut body = String::new();
        for i in 0..80 {
            body.push_str(&format!("line {i} filler words stay put\n"));
        }
        body.push_str("NeedleWord\n");
        fs::write(root.join("notes/long.md"), format!("# Long\n\n{body}")).expect("long");
        fs::write(root.join("notes/abc.md"), "nothing special\n").expect("abc");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let hits = idx.search_content("NeedleWord").expect("search");
        let hit = hits
            .iter()
            .find(|hit| hit.path.contains("long.md"))
            .expect("long hit");
        let snippet = hit.snippet.as_deref().unwrap_or("");
        assert!(snippet.contains("«NeedleWord»"), "{snippet}");
        assert!(!snippet.contains('\n'), "{snippet}");
        let raw = fs::read_to_string(root.join("notes/long.md")).expect("read");
        let lower = raw.to_lowercase();
        let byte = lower.find("needleword").expect("term");
        let at = lower[..byte].chars().count();
        assert_eq!(hit.at, Some(at));
        assert!(at > 400, "{at}");
        let files = idx.search_content("ac").expect("filename");
        let abc = files
            .iter()
            .find(|hit| hit.path.contains("abc.md"))
            .expect("abc hit");
        assert_eq!(abc.snippet.as_deref(), Some("filename"));
        assert_eq!(abc.at, None);
        let parts = marked_parts("see «NeedleWord» here");
        assert_eq!(
            parts,
            vec![
                ("see ".to_string(), false),
                ("NeedleWord".to_string(), true),
                (" here".to_string(), false),
            ]
        );
    }

    #[test]
    fn search_files_matches_alias_and_frontmatter_title() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(
            root.join("notes/hello.md"),
            "---\ntitle: Greeting\naliases: [howdy, yo]\n---\n# Greeting\n",
        )
        .expect("write");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let by_alias = idx.search_files("howdy").expect("alias");
        assert!(
            by_alias.iter().any(|h| h.path.contains("hello.md")),
            "{by_alias:?}"
        );
        let by_title = idx.search_files("Greeting").expect("title");
        assert!(
            by_title.iter().any(|h| h.title.contains("Greeting")),
            "{by_title:?}"
        );
    }

    #[test]
    fn resolve_wikilink_by_stem_and_title() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(
            root.join("notes/hello.md"),
            "---\ntitle: Greeting\naliases: [howdy]\n---\n# Greeting\n",
        )
        .expect("write");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let by_stem = idx.resolve_wikilink("hello").expect("stem");
        assert_eq!(by_stem.as_deref(), Some("notes/hello.md"));
        let by_alias = idx.resolve_wikilink("howdy").expect("alias");
        assert_eq!(by_alias.as_deref(), Some("notes/hello.md"));
        let missing = idx.resolve_wikilink("nope").expect("miss");
        assert!(missing.is_none());
    }

    #[test]
    fn resolve_link_prefers_the_exact_path_and_keeps_short_names_ambiguous() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::create_dir_all(root.join("a")).expect("a");
        fs::create_dir_all(root.join("b")).expect("b");
        fs::write(root.join("a/Plan.md"), "---\ntitle: Plan\n---\n# Plan\n").expect("a");
        fs::write(root.join("b/Plan.md"), "---\ntitle: Plan\n---\n# Plan\n").expect("b");
        fs::write(root.join("a/Source.md"), "See [other](../b/Plan.md).\n").expect("src");
        fs::write(root.join("notes/index.md"), "See [[Plan]].\n").expect("index");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");

        assert_eq!(
            idx.resolve_link("b/Plan.md", None).expect("exact"),
            ResolvedLink::Exact("b/Plan.md".into())
        );
        let ambiguous = idx.resolve_link("Plan", None).expect("short");
        match ambiguous {
            ResolvedLink::Ambiguous(hits) => {
                let paths: Vec<_> = hits.into_iter().map(|hit| hit.path).collect();
                assert_eq!(
                    paths,
                    vec!["a/Plan.md".to_string(), "b/Plan.md".to_string()]
                );
            }
            other => panic!("expected both Plan notes, got {other:?}"),
        }
        assert_eq!(
            idx.resolve_link("../b/Plan.md", Some(Path::new("a/Source.md")))
                .expect("relative"),
            ResolvedLink::Exact("b/Plan.md".into())
        );
        assert_eq!(
            idx.resolve_link("Plan", Some(Path::new("a/Source.md")))
                .expect("sibling"),
            ResolvedLink::Exact("a/Plan.md".into())
        );
        assert!(idx.resolve_wikilink("Plan").expect("wiki").is_none());

        let conn = Connection::open(&idx.path).expect("reader");
        let relative: Option<String> = conn
            .query_row(
                "SELECT f.path FROM links l
                 JOIN files f ON f.id = l.dst_note_id
                 WHERE l.dst_raw = '../b/Plan.md'",
                [],
                |row| row.get(0),
            )
            .optional()
            .expect("query");
        assert_eq!(relative.as_deref(), Some("b/Plan.md"));
        let short: Option<i64> = conn
            .query_row(
                "SELECT l.dst_note_id FROM links l
                 JOIN files src ON src.id = l.src_note_id
                 WHERE l.dst_raw = 'Plan' AND src.path = 'notes/index.md'",
                [],
                |row| row.get(0),
            )
            .optional()
            .expect("query")
            .flatten();
        assert!(
            short.is_none(),
            "an ambiguous short name must not pick a note"
        );
    }

    #[test]
    fn suffix_paths_resolve_after_exact_and_relative_miss() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::create_dir_all(root.join("projects/dd-launcher")).expect("dir");
        fs::create_dir_all(root.join("xdd-launcher")).expect("dir");
        fs::create_dir_all(root.join("archive/dd-launcher")).expect("dir");
        fs::write(root.join("projects/dd-launcher/README.md"), "# Launcher\n").expect("a");
        fs::write(root.join("xdd-launcher/README.md"), "# Nope\n").expect("b");
        fs::write(root.join("archive/dd-launcher/README.md"), "# Other\n").expect("c");
        fs::write(
            root.join("projects/dd-launcher/Note.md"),
            "See [exact](README.md).\n",
        )
        .expect("note");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        match idx.resolve_link("dd-launcher/README", None).expect("many") {
            ResolvedLink::Ambiguous(hits) => {
                let paths: Vec<_> = hits.into_iter().map(|hit| hit.path).collect();
                assert_eq!(
                    paths,
                    vec![
                        "archive/dd-launcher/README.md".to_string(),
                        "projects/dd-launcher/README.md".to_string(),
                    ]
                );
            }
            other => panic!("expected a chooser, got {other:?}"),
        }
        fs::remove_file(root.join("archive/dd-launcher/README.md")).expect("rm");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        assert_eq!(
            idx.resolve_link("dd-launcher/README", None)
                .expect("unique"),
            ResolvedLink::Exact("projects/dd-launcher/README.md".into())
        );
        assert_eq!(
            idx.resolve_link("DD-launcher/README", None).expect("case"),
            ResolvedLink::Missing
        );
        assert_eq!(
            idx.resolve_link("README.md", Some(Path::new("projects/dd-launcher/Note.md")))
                .expect("relative"),
            ResolvedLink::Exact("projects/dd-launcher/README.md".into())
        );
        assert_eq!(
            idx.resolve_link("projects/dd-launcher/README", None)
                .expect("exact"),
            ResolvedLink::Exact("projects/dd-launcher/README.md".into())
        );
    }

    #[test]
    fn a_reader_does_not_see_a_partial_rebuild() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        for name in ["one", "two", "three"] {
            fs::write(root.join(format!("notes/{name}.md")), format!("# {name}\n")).expect("note");
        }
        Index::rebuild(&vault).expect("first");
        struct ClearProbe;
        impl Drop for ClearProbe {
            fn drop(&mut self) {
                set_rebuild_probe(None);
            }
        }
        let _guard = ClearProbe;
        set_rebuild_probe(Some(reader_still_sees_three));
        fs::write(root.join("notes/four.md"), "# four\n").expect("four");
        Index::rebuild(&vault).expect("second");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let hits = idx.search_files("four").expect("search");
        assert!(hits.iter().any(|hit| hit.path.contains("four.md")));
    }

    fn reader_still_sees_three(path: &Path) {
        let conn = Connection::open(path).expect("reader");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
            .expect("count");
        assert!(
            count >= 3,
            "a second reader saw {count} notes while the rebuild was unpublished"
        );
    }

    #[test]
    fn a_failed_rebuild_keeps_the_previous_index() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(root.join("notes/hello.md"), "# Hello\n\nUniqueKeep\n").expect("hello");
        Index::rebuild(&vault).expect("first");
        let blocked = root.join("notes/blocked.md");
        fs::write(&blocked, "# blocked\n").expect("blocked");
        let mut perms = fs::metadata(&blocked).expect("meta").permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&blocked, perms.clone()).expect("chmod");
        let readable = fs::read(&blocked).is_ok();
        let rebuilt = Index::rebuild(&vault);
        perms.set_mode(0o644);
        fs::set_permissions(&blocked, perms).expect("restore");
        if readable {
            assert!(rebuilt.is_ok(), "root can still read mode 000");
        } else {
            assert!(rebuilt.is_err(), "an unreadable note should fail the walk");
        }
        let idx = Index::open(&vault.meta_dir).expect("open");
        let hits = idx.search_content("UniqueKeep").expect("search");
        assert!(
            hits.iter().any(|hit| hit.path.contains("hello.md")),
            "{hits:?}"
        );
    }

    #[test]
    fn frontmatter_tags_only_drops_inline_tags_and_keeps_numeric_frontmatter() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        let cfg = vault.meta_dir.join("config.toml");
        let mut text = fs::read_to_string(&cfg).expect("cfg");
        text.push_str("frontmatter_tags_only = true\n");
        fs::write(&cfg, text).expect("write");
        fs::write(
            root.join("notes/hello.md"),
            "---\ntags: [123, godot]\n---\n#211 #godot #inline\n",
        )
        .expect("note");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let names: Vec<String> = {
            let mut stmt = idx
                .conn
                .prepare("SELECT name FROM tags ORDER BY name")
                .expect("prep");
            stmt.query_map([], |row| row.get(0))
                .expect("query")
                .collect::<Result<Vec<_>, _>>()
                .expect("rows")
        };
        assert_eq!(names, vec!["123".to_string(), "godot".to_string()]);
    }

    #[test]
    fn backlinks_include_line_heading_alias_and_embeds_but_not_ambiguous() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::create_dir_all(root.join("a")).expect("a");
        fs::create_dir_all(root.join("b")).expect("b");
        fs::write(root.join("notes/target.md"), "# Target\n").expect("target");
        fs::write(root.join("a/Plan.md"), "# Plan\n").expect("a");
        fs::write(root.join("b/Plan.md"), "# Plan\n").expect("b");
        fs::write(
            root.join("notes/from.md"),
            "---\ntitle: From\n---\nSee [[target#Heading|Alias]] and ![[target]].\n[[Plan]]\n",
        )
        .expect("from");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let rows = idx.backlinks("notes/target.md").expect("back");
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.iter().any(|row| {
            row.src_path == "notes/from.md"
                && row.kind == "wiki"
                && row.line == 4
                && row.shown == "target"
        }));
        assert!(rows.iter().any(|row| row.kind == "embed" && row.line == 4));
        assert!(idx.backlinks("a/Plan.md").expect("amb").is_empty());
        assert!(idx.backlinks("b/Plan.md").expect("amb").is_empty());
        let hits = idx.backlink_hits("notes/target.md", "embed").expect("hits");
        assert_eq!(hits.len(), 1);
        assert!(hits[0]
            .snippet
            .as_deref()
            .unwrap()
            .contains("line 4 · embed"));
    }

    #[test]
    fn opening_a_v1_index_adds_the_line_column() {
        let dir = tempfile::tempdir().expect("tmp");
        let meta = dir.path().join("meta");
        fs::create_dir_all(&meta).expect("meta");
        let path = meta.join("index.db");
        {
            let conn = Connection::open(&path).expect("create");
            conn.execute_batch(
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY);
                 INSERT INTO schema_migrations (version) VALUES (1);
                 CREATE TABLE links (
                   id INTEGER PRIMARY KEY,
                   src_note_id INTEGER NOT NULL,
                   dst_raw TEXT NOT NULL,
                   dst_note_id INTEGER,
                   dst_heading TEXT,
                   kind TEXT NOT NULL
                 );",
            )
            .expect("v1");
        }
        let idx = Index::open(&meta).expect("open");
        let has: i64 = idx
            .conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('links') WHERE name = 'src_line'",
                [],
                |row| row.get(0),
            )
            .expect("pragma");
        assert_eq!(has, 1);
        let version: i64 = idx
            .conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("version");
        assert_eq!(version, 2);
    }

    #[test]
    fn link_health_skips_real_files_and_does_not_write() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join("notes")).expect("notes");
        fs::create_dir_all(root.join("assets")).expect("assets");
        fs::create_dir_all(root.join("a")).expect("a");
        fs::create_dir_all(root.join("b")).expect("b");
        fs::write(root.join("assets/pic.png"), b"png").expect("png");
        fs::write(
            root.join("notes/kept.md"),
            "See [pic](../assets/pic.png) and [x](url) and [[YYYY]].\n",
        )
        .expect("kept");
        fs::write(root.join("notes/orphan.md"), "# Alone\n").expect("orphan");
        fs::write(root.join("a/Plan.md"), "# Plan\n").expect("a");
        fs::write(root.join("b/Plan.md"), "# Plan\n").expect("b");
        fs::write(root.join("notes/from.md"), "[[Plan]]\n").expect("from");
        let before = dir_names(&root);
        let report = link_health(&root).expect("health");
        assert_eq!(before, dir_names(&root));
        assert!(report.unresolved.iter().any(|item| item.shown == "url"));
        assert!(report.unresolved.iter().any(|item| item.shown == "YYYY"));
        assert!(!report
            .unresolved
            .iter()
            .any(|item| item.shown.contains("pic.png")));
        assert!(report
            .orphans
            .iter()
            .any(|item| item.path == "notes/orphan.md"));
        assert!(report.ambiguous.iter().any(|item| item.shown == "Plan"));
        assert!(!report.is_clean());
    }

    #[test]
    fn note_graph_merges_repeat_edges_and_drops_self_links() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(
            root.join("notes/a.md"),
            "---\ntags: [alpha]\n---\nSee [[b]] and [[b#H|again]] and [[a]].\n",
        )
        .expect("a");
        fs::write(root.join("notes/b.md"), "# B\n").expect("b");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let graph = idx.note_graph().expect("graph");
        assert!(graph.nodes.len() >= 2, "{:?}", graph.nodes);
        let a = graph
            .nodes
            .iter()
            .find(|node| node.path == "notes/a.md")
            .expect("a");
        assert_eq!(a.folder, "notes");
        assert_eq!(a.tags, vec!["alpha".to_string()]);
        assert_eq!(graph.edges.len(), 1, "{:?}", graph.edges);
        assert_eq!(graph.edges[0].src, "notes/a.md");
        assert_eq!(graph.edges[0].dst, "notes/b.md");
        assert_eq!(graph.edges[0].count, 2);
        let empty = tempfile::tempdir().expect("empty");
        let empty_root = empty.path().join("bare");
        let empty_vault = init(&empty_root).expect("init");
        Index::rebuild(&empty_vault).expect("rebuild");
        let empty_idx = Index::open(&empty_vault.meta_dir).expect("open");
        let empty_graph = empty_idx.note_graph().expect("empty");
        assert!(empty_graph.nodes.is_empty());
        assert!(empty_graph.edges.is_empty());
    }

    #[test]
    fn link_map_lists_outgoing_and_backlinks_as_a_tree() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("vault");
        let vault = init(&root).expect("init");
        fs::write(root.join("notes/b.md"), "# B\n").expect("b");
        fs::write(root.join("notes/a.md"), "See [[b]] and [[nope]].\n").expect("a");
        Index::rebuild(&vault).expect("rebuild");
        let idx = Index::open(&vault.meta_dir).expect("open");
        let rows = idx.link_map("notes/b.md").expect("map");
        assert_eq!(rows[0].label, "Outgoing");
        assert!(rows[0].path.is_empty());
        assert_eq!(rows[1].label, "  (none)");
        assert_eq!(rows[2].label, "Backlinks");
        assert_eq!(rows[3].path, "notes/a.md");
        assert!(rows[3].label.contains("line 1 · wikilink"), "{:?}", rows[3]);
        let from_a = idx.link_map("notes/a.md").expect("a");
        assert!(from_a.iter().any(|row| row.path == "notes/b.md"));
        assert!(from_a.iter().any(|row| {
            row.path.is_empty() && row.label.contains("nope") && row.label.contains("missing")
        }));
        let alone = idx.link_map("notes/missing.md").expect("none");
        assert_eq!(alone.len(), 4);
        assert!(alone.iter().all(|row| row.path.is_empty()));
    }

    fn dir_names(root: &Path) -> Vec<String> {
        let mut names = Vec::new();
        fn walk(dir: &Path, root: &Path, names: &mut Vec<String>) {
            for entry in fs::read_dir(dir).expect("read") {
                let entry = entry.expect("entry");
                let path = entry.path();
                let rel = path.strip_prefix(root).unwrap_or(&path);
                names.push(rel.display().to_string());
                if path.is_dir() {
                    walk(&path, root, names);
                }
            }
        }
        walk(root, root, &mut names);
        names.sort();
        names
    }
}
