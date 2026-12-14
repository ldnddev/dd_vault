//! ropey buffer + vim-flavored mode layer.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use unicode_width::UnicodeWidthChar;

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

use ropey::Rope;

mod error;
mod keys;
mod line;

pub use error::Error;
pub use keys::Key;
pub use line::{
    line_backspace, line_click, line_delete, line_end, line_home, line_insert, line_insert_str,
    line_left, line_len, line_parts, line_right, sanitize_hex_paste, sanitize_paste,
};

const MAX_OPEN_BYTES: u64 = 2_000_000;

fn read_nofollow_string(path: &Path) -> Result<String, Error> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW);
    }
    let file = opts.open(path)?;
    let mut buf = String::new();
    file.take(MAX_OPEN_BYTES).read_to_string(&mut buf)?;
    Ok(buf)
}

fn write_nofollow(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "refusing to replace a symlink",
            )));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = parent.join(format!(".{}.ddedit-tmp-{}", file_name, std::process::id()));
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
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            if !meta.file_type().is_symlink() {
                std::fs::set_permissions(&temp, meta.permissions())?;
            }
        }
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    write_result
}

/// Display columns of one tab stop. Matches the usual editor tab.
pub const TAB_STOP: usize = 8;

/// Display columns of `ch` when it begins at `column`. A tab advances to the next stop.
pub fn char_display_width(ch: char, column: usize) -> usize {
    if ch == '\t' {
        TAB_STOP - (column % TAB_STOP)
    } else {
        UnicodeWidthChar::width(ch).unwrap_or(0)
    }
}

/// Display column before each char, plus the column after the last char.
fn line_columns(line: &str) -> Vec<usize> {
    let mut cols = Vec::with_capacity(line.chars().count() + 1);
    let mut acc = 0usize;
    cols.push(0);
    for ch in line.chars() {
        acc += char_display_width(ch, acc);
        cols.push(acc);
    }
    cols
}

/// Display columns from the start of `line` up to `char_index`.
pub fn display_col(line: &str, char_index: usize) -> usize {
    let cols = line_columns(line);
    let at = char_index.min(cols.len().saturating_sub(1));
    cols[at]
}

/// Display columns occupied by `line`.
pub fn display_width(line: &str) -> usize {
    display_col(line, usize::MAX)
}

/// Char index of the glyph that covers display column `target`.
/// A combining mark stays with the base character. Past the end is the char count.
pub fn char_at_display(line: &str, target: usize) -> usize {
    char_covering(line, 0, target)
}

fn char_covering(line: &str, start: usize, target: usize) -> usize {
    let cols = line_columns(line);
    let n = cols.len().saturating_sub(1);
    let start = start.min(n);
    for i in start..n {
        if cols[i + 1] == cols[i] {
            continue;
        }
        if target < cols[i + 1] {
            return i;
        }
    }
    n
}

/// Snap `target` left to the start of the glyph that contains it.
pub fn glyph_floor(line: &str, target: usize) -> usize {
    let at = char_at_display(line, target);
    let cols = line_columns(line);
    if at >= cols.len() {
        return target;
    }
    cols[at].min(target)
}

/// Visible slice of `line` beginning at display column `origin`, at most `cols` wide.
/// Returns the text and how many chars were skipped.
pub fn display_window(line: &str, origin: usize, cols: usize) -> (String, usize) {
    if cols == 0 {
        return (String::new(), 0);
    }
    let columns = line_columns(line);
    let n = columns.len().saturating_sub(1);
    let mut start = n;
    for i in 0..n {
        if columns[i + 1] > origin || columns[i] >= origin {
            start = i;
            break;
        }
    }
    let base = columns.get(start).copied().unwrap_or(0);
    let mut end = start;
    while end < n {
        let next = columns[end + 1];
        if next > base && next - base > cols {
            break;
        }
        end += 1;
    }
    let text: String = line.chars().skip(start).take(end - start).collect();
    (text, start)
}

/// Char index where each visual row of `line` starts.
///
/// Breaks on whitespace the way the preview does (`Wrap { trim: false }`): a word
/// moves to the next row instead of splitting, and a word longer than `width`
/// still breaks. Width is display columns, so a tab, `東京`, or an emoji takes
/// the cells it paints. `usize::MAX` is one row. Spaces that separate the wrapped
/// word stay at the end of the row they fit on, so cursor columns stay contiguous.
pub fn wrap_row_starts(line: &str, width: usize) -> Vec<usize> {
    if width == 0 || width == usize::MAX {
        return vec![0];
    }
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    if n == 0 {
        return vec![0];
    }
    let cols = line_columns(line);
    let mut starts = vec![0];
    let mut i = 0;
    while i < n {
        if cols[n] - cols[i] <= width {
            break;
        }
        let limit = cols[i] + width;
        let mut break_at = None;
        let mut k = i;
        while k < n && cols[k] < limit {
            if chars[k].is_whitespace() {
                let mut run_end = k;
                while run_end < n && chars[run_end].is_whitespace() {
                    run_end += 1;
                }
                if cols[run_end] > limit {
                    break;
                }
                let mut word_end = run_end;
                while word_end < n && !chars[word_end].is_whitespace() {
                    word_end += 1;
                }
                let word_len = cols[word_end] - cols[run_end];
                if k > i && word_len > 0 && cols[run_end] - cols[i] + word_len > width {
                    break_at = Some(run_end);
                    break;
                }
            }
            k += 1;
        }
        let next = break_at.unwrap_or(k.max(i + 1));
        if next <= i || next >= n {
            break;
        }
        starts.push(next);
        i = next;
    }
    starts
}

/// Visual row and character column of a caret within that row.
/// A caret just past a full row gets its own row.
pub fn visual_cursor(line: &str, col: usize, width: usize) -> (usize, usize) {
    if width == usize::MAX {
        return (0, col);
    }
    let len = line.chars().count();
    let col = col.min(len);
    let starts = wrap_row_starts(line, width);
    let row = visual_row(line, &starts, len, col, width);
    if row >= starts.len() {
        return (row, 0);
    }
    (row, col.saturating_sub(starts[row]))
}

fn visual_row(line: &str, starts: &[usize], len: usize, col: usize, width: usize) -> usize {
    if starts.is_empty() || width == usize::MAX {
        return 0;
    }
    let mut row = 0;
    for (i, &start) in starts.iter().enumerate() {
        if start <= col {
            row = i;
        }
    }
    let start = starts[row];
    let cols = line_columns(line);
    let end = col.min(cols.len().saturating_sub(1));
    let from = start.min(cols.len().saturating_sub(1));
    if col == len && len > start && cols[end] - cols[from] == width && row + 1 == starts.len() {
        return row + 1;
    }
    row
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    Command,
    Search,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::Command => "COMMAND",
            Self::Search => "SEARCH",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    None,
    G,
    D,
    Y,
    Mark,
    Jump,
    Register,
}

#[derive(Clone, Debug, Default)]
struct Yank {
    text: String,
    linewise: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitOp {
    Pull,
    Push,
    Commit,
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Save,
    Quit,
    QuitForce,
    SaveQuit,
    Open(String),
    Help,
    WikiPicker,
    Git(GitOp),
    Daily,
    AiToggle,
    AiOn,
    AiOff,
    AiPrompt(String),
    /// Empty name opens the provider prompt.
    AiProvider(String),
    /// `None` opens the key prompt; `Some` stores the key.
    AiKey(Option<String>),
    /// `None` opens the model prompt; `Some` sets the model id.
    AiModel(Option<String>),
    Error(String),
    Info(String),
    /// Yanked text (`y`, `yy`, visual `y`) for the OS clipboard.
    CopyClipboard(String),
    /// Follow `[[wikilink]]` or local markdown link under the caret.
    FollowLink {
        from_gf: bool,
    },
    /// Open the link under the caret in the default app (`gx`).
    OpenExternal,
}

#[derive(Clone, Debug)]
pub struct Editor {
    rope: Rope,
    cursor: usize,
    preferred_col: usize,
    pub mode: Mode,
    pub path: Option<PathBuf>,
    pub rel: Option<String>,
    pub dirty: bool,
    pub scroll: usize,
    /// Visual rows of `scroll`'s buffer line that sit above the viewport.
    pub scroll_off: usize,
    /// When true, the viewport follows the caret (keyboard / click). Mouse-wheel pan clears it.
    pub follow_caret: bool,
    /// Display columns hidden to the left when wrap is off.
    pub scroll_x: usize,
    undo: Vec<(Rope, usize)>,
    undo_at: usize,
    /// Stack index whose text matches the last successful save. `usize::MAX` once that revision was discarded.
    saved_at: usize,
    visual_anchor: Option<usize>,
    visual_line: bool,
    unnamed: Yank,
    registers: HashMap<char, Yank>,
    pending_register: Option<char>,
    marks: HashMap<char, usize>,
    search: String,
    count: usize,
    pending: Pending,
    pub cmdline: String,
    /// Character index into [`Self::cmdline`].
    pub cmdline_cursor: usize,
}

impl Default for Editor {
    fn default() -> Self {
        Self::empty()
    }
}

impl Editor {
    pub fn empty() -> Self {
        let rope = Rope::new();
        Self {
            undo: vec![(rope.clone(), 0)],
            undo_at: 0,
            rope,
            cursor: 0,
            preferred_col: 0,
            mode: Mode::Normal,
            path: None,
            rel: None,
            dirty: false,
            scroll: 0,
            scroll_off: 0,
            follow_caret: true,
            scroll_x: 0,
            saved_at: 0,
            visual_anchor: None,
            visual_line: false,
            unnamed: Yank::default(),
            registers: HashMap::new(),
            pending_register: None,
            marks: HashMap::new(),
            search: String::new(),
            count: 0,
            pending: Pending::None,
            cmdline: String::new(),
            cmdline_cursor: 0,
        }
    }

    fn clear_cmdline(&mut self) {
        self.cmdline = String::new();
        self.cmdline_cursor = 0;
    }

    pub fn open(path: PathBuf, rel: String) -> Result<Self, Error> {
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to open a symlink",
            )));
        }
        if meta.len() > MAX_OPEN_BYTES {
            return Err(Error::TooLarge(path));
        }
        let text = read_nofollow_string(&path)?;
        let mut ed = Self::empty();
        ed.rope = Rope::from_str(&text);
        ed.path = Some(path);
        ed.rel = Some(rel);
        ed.undo = vec![(ed.rope.clone(), 0)];
        ed.undo_at = 0;
        Ok(ed)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn line(&self, idx: usize) -> String {
        if idx >= self.rope.len_lines() {
            return String::new();
        }
        let mut s = self.rope.line(idx).to_string();
        if s.ends_with('\n') {
            s.pop();
            if s.ends_with('\r') {
                s.pop();
            }
        }
        s
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn visual_linewise(&self) -> bool {
        self.visual_line
    }

    pub fn restore_view(&mut self, cursor: usize, scroll: usize, scroll_off: usize) {
        let len = self.rope.len_chars();
        self.cursor = cursor.min(len);
        self.scroll = scroll.min(self.line_count().saturating_sub(1));
        self.scroll_off = scroll_off;
        self.follow_caret = true;
        self.sync_col();
    }

    /// Keep the caret's glyph inside a non-wrapping window of `cols` display columns.
    pub fn ensure_scroll_x(&mut self, cols: usize) {
        if cols == 0 {
            return;
        }
        let (line, col) = self.cursor_line_col();
        let text = self.line(line);
        let caret = display_col(&text, col);
        let next = display_col(&text, col.saturating_add(1));
        let glyph = next.saturating_sub(caret).max(1);
        if caret < self.scroll_x {
            self.scroll_x = caret;
        } else if caret + glyph > self.scroll_x + cols {
            self.scroll_x = (caret + glyph).saturating_sub(cols);
        }
        self.scroll_x = glyph_floor(&text, self.scroll_x);
        if caret < self.scroll_x {
            self.scroll_x = caret;
        }
    }

    pub fn go_line(&mut self, n: usize) {
        let dest = n.saturating_sub(1).min(self.line_count().saturating_sub(1));
        self.cursor = self.line_start(dest);
        self.follow_caret = true;
        self.sync_col();
    }

    pub fn cursor_line_col(&self) -> (usize, usize) {
        let line = self
            .rope
            .char_to_line(self.cursor.min(self.rope.len_chars()));
        let start = self.rope.line_to_char(line);
        (line, self.cursor.saturating_sub(start))
    }

    /// Gutter width in columns, including the trailing space after the number.
    pub fn gutter_cols(&self) -> u16 {
        (self.line_count().to_string().len().max(3) + 1) as u16
    }

    pub fn pos_at(&self, line: usize, col: usize, insert: bool) -> usize {
        if self.rope.len_chars() == 0 {
            return 0;
        }
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start(line);
        let end = if insert {
            self.line_insert_end(line)
        } else {
            self.line_last_char(line)
        };
        let max_col = end.saturating_sub(start);
        start + col.min(max_col)
    }

    /// Click: place caret. Keeps INSERT; otherwise NORMAL. Clears visual.
    pub fn click_to(&mut self, line: usize, col: usize) {
        if matches!(self.mode, Mode::Command | Mode::Search | Mode::Visual) {
            self.clear_cmdline();
            self.visual_anchor = None;
            self.mode = Mode::Normal;
        }
        let insert = self.mode == Mode::Insert;
        self.cursor = self.pos_at(line, col, insert);
        self.follow_caret = true;
        self.sync_col();
    }

    /// Start a mouse selection (charwise or linewise visual).
    pub fn begin_mouse_select(&mut self, line: usize, col: usize, linewise: bool) {
        self.clear_cmdline();
        self.cursor = self.pos_at(line, col, true);
        self.visual_anchor = Some(self.cursor);
        self.visual_line = linewise;
        self.mode = Mode::Visual;
        self.follow_caret = true;
        self.sync_col();
    }

    pub fn update_mouse_select(&mut self, line: usize, col: usize) {
        if self.mode != Mode::Visual {
            return;
        }
        self.cursor = self.pos_at(line, col, true);
        self.follow_caret = true;
        self.sync_col();
    }

    /// Drop visual if the selection never moved off the anchor.
    pub fn finish_mouse_select(&mut self) {
        if self.mode != Mode::Visual {
            return;
        }
        if self.visual_line {
            return;
        }
        if self.visual_anchor == Some(self.cursor) {
            self.mode = Mode::Normal;
            self.visual_anchor = None;
        }
    }

    pub fn ensure_scroll(&mut self, height: usize) {
        self.ensure_scroll_wrapped(height, usize::MAX);
    }

    /// Keep the caret's wrapped row on screen. `width` is the text columns
    /// available beside the gutter; `usize::MAX` disables wrapping.
    pub fn ensure_scroll_wrapped(&mut self, height: usize, width: usize) {
        if height == 0 {
            return;
        }
        let width = Self::view_width(width);
        let caret = self.caret_pos();
        let cursor_at = self.flat_of(
            caret.0,
            self.row_of_line(caret.0, caret.1, width),
            width,
            caret,
        );
        let mut origin = self.origin_flat(width, caret);
        if cursor_at < origin {
            origin = cursor_at;
        } else if cursor_at >= origin.saturating_add(height) {
            origin = cursor_at + 1 - height;
        }
        let max_origin = self.total_rows(width, caret).saturating_sub(height);
        if origin > max_origin {
            origin = max_origin;
        }
        self.set_origin(origin, width, caret);
    }

    /// Keep the origin inside the document. Does not move to the caret.
    pub fn clamp_scroll_wrapped(&mut self, height: usize, width: usize) {
        if height == 0 {
            return;
        }
        let width = Self::view_width(width);
        let caret = self.caret_pos();
        let max_origin = self.total_rows(width, caret).saturating_sub(height);
        let origin = self.origin_flat(width, caret).min(max_origin);
        self.set_origin(origin, width, caret);
    }

    /// Move the viewport by `delta` visual rows. The caret may leave the screen.
    pub fn scroll_wrapped(&mut self, delta: isize, height: usize, width: usize) {
        if height == 0 {
            return;
        }
        self.follow_caret = false;
        let width = Self::view_width(width);
        let caret = self.caret_pos();
        let max_origin = self.total_rows(width, caret).saturating_sub(height);
        let origin = (self.origin_flat(width, caret) as isize + delta).clamp(0, max_origin as isize)
            as usize;
        self.set_origin(origin, width, caret);
    }

    /// Map a viewport row and a column inside the text (not the gutter) to a buffer position.
    pub fn hit_wrapped(&self, view_row: usize, content_col: usize, width: usize) -> (usize, usize) {
        let width = Self::view_width(width);
        let caret = self.caret_pos();
        let last = self.line_count().saturating_sub(1);
        let mut idx = self.scroll.min(last);
        let mut off = self.scroll_off;
        let mut row_left = view_row;
        loop {
            let rows = self.line_rows_at(idx, width, caret);
            let off_clamped = off.min(rows.saturating_sub(1));
            let visible = rows - off_clamped;
            if row_left < visible || idx == last {
                let wrap_row = off_clamped + row_left.min(visible.saturating_sub(1));
                let col = self.col_on_visual_row(idx, wrap_row, content_col, width);
                return (idx, col);
            }
            row_left -= visible;
            off = 0;
            idx += 1;
        }
    }

    fn view_width(width: usize) -> usize {
        if width == 0 {
            1
        } else {
            width
        }
    }

    fn caret_pos(&self) -> (usize, usize) {
        self.cursor_line_col()
    }

    fn row_of_line(&self, idx: usize, col: usize, width: usize) -> usize {
        if width == usize::MAX {
            return 0;
        }
        let text = self.line(idx);
        let len = text.chars().count();
        visual_row(
            &text,
            &wrap_row_starts(&text, width),
            len,
            col.min(len),
            width,
        )
    }

    fn col_on_visual_row(
        &self,
        idx: usize,
        wrap_row: usize,
        content_col: usize,
        width: usize,
    ) -> usize {
        let text = self.line(idx);
        if width == usize::MAX {
            return char_at_display(&text, self.scroll_x + content_col);
        }
        let len = text.chars().count();
        let starts = wrap_row_starts(&text, width);
        if wrap_row >= starts.len() {
            return len;
        }
        let start = starts[wrap_row];
        let end = starts.get(wrap_row + 1).copied().unwrap_or(len);
        if end <= start {
            return start;
        }
        let origin = display_col(&text, start);
        char_covering(&text, start, origin + content_col).min(end)
    }

    /// Visual rows this buffer line occupies, including the insert caret past a full row.
    fn line_rows_at(&self, idx: usize, width: usize, caret: (usize, usize)) -> usize {
        if width == usize::MAX {
            return 1;
        }
        let text = self.line(idx);
        let len = text.chars().count();
        let starts = wrap_row_starts(&text, width);
        let base = starts.len().max(1);
        if idx == caret.0 {
            base.max(visual_row(&text, &starts, len, caret.1.min(len), width) + 1)
        } else {
            base
        }
    }

    fn total_rows(&self, width: usize, caret: (usize, usize)) -> usize {
        (0..self.line_count())
            .map(|i| self.line_rows_at(i, width, caret))
            .sum()
    }

    fn flat_of(&self, line: usize, row: usize, width: usize, caret: (usize, usize)) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let mut n = 0usize;
        for i in 0..line {
            n += self.line_rows_at(i, width, caret);
        }
        let rows = self.line_rows_at(line, width, caret);
        n + row.min(rows.saturating_sub(1))
    }

    /// Wrapped visual rows in the buffer (caret may add a row past a full line).
    pub fn visual_len(&self, width: usize) -> usize {
        let width = Self::view_width(width);
        self.total_rows(width, self.caret_pos())
    }

    /// Visual row at the top of the viewport.
    pub fn visual_origin(&self, width: usize) -> usize {
        let width = Self::view_width(width);
        self.origin_flat(width, self.caret_pos())
    }

    fn origin_flat(&self, width: usize, caret: (usize, usize)) -> usize {
        let last = self.line_count().saturating_sub(1);
        let scroll = self.scroll.min(last);
        let mut n = 0usize;
        for i in 0..scroll {
            n += self.line_rows_at(i, width, caret);
        }
        let rows = self.line_rows_at(scroll, width, caret);
        n + self.scroll_off.min(rows.saturating_sub(1))
    }

    fn set_origin(&mut self, mut flat: usize, width: usize, caret: (usize, usize)) {
        let nlines = self.line_count();
        for i in 0..nlines {
            let rows = self.line_rows_at(i, width, caret);
            if flat < rows || i + 1 == nlines {
                self.scroll = i;
                self.scroll_off = flat.min(rows.saturating_sub(1));
                return;
            }
            flat -= rows;
        }
        self.scroll = 0;
        self.scroll_off = 0;
    }

    pub fn mark_saved(&mut self) {
        let recorded = self
            .undo
            .get(self.undo_at)
            .is_some_and(|(rope, _)| rope == &self.rope);
        if !recorded {
            self.snapshot();
        }
        self.saved_at = self.undo_at;
        self.dirty = false;
    }

    /// Reload file contents from disk, keeping caret/scroll when possible.
    pub fn reload_from_disk(&mut self) -> Result<(), Error> {
        let path = self.path.clone().ok_or(Error::NoPath)?;
        let rel = self.rel.clone().ok_or(Error::NoPath)?;
        let cursor = self.cursor;
        let scroll = self.scroll;
        let scroll_off = self.scroll_off;
        let preferred = self.preferred_col;
        let mode = self.mode;
        let next = Self::open(path, rel)?;
        let len = next.rope.len_chars();
        self.rope = next.rope;
        self.undo = next.undo;
        self.undo_at = next.undo_at;
        self.saved_at = 0;
        self.dirty = false;
        self.cursor = cursor.min(len);
        self.scroll = scroll;
        self.scroll_off = scroll_off;
        self.preferred_col = preferred;
        self.mode = match mode {
            Mode::Insert | Mode::Normal => mode,
            _ => Mode::Normal,
        };
        self.visual_anchor = None;
        self.clear_cmdline();
        Ok(())
    }

    pub fn save_to_disk(&self) -> Result<(), Error> {
        let Some(path) = &self.path else {
            return Err(Error::NoPath);
        };
        write_nofollow(path, self.text().as_bytes())?;
        Ok(())
    }

    pub fn handle(&mut self, key: Key) -> Action {
        self.follow_caret = true;
        match self.mode {
            Mode::Insert => self.handle_insert(key),
            Mode::Normal => self.handle_normal(key),
            Mode::Visual => self.handle_visual(key),
            Mode::Command => self.handle_command(key),
            Mode::Search => self.handle_search(key),
        }
    }

    fn take_count(&mut self) -> usize {
        let n = if self.count == 0 { 1 } else { self.count };
        self.count = 0;
        n
    }

    fn snapshot(&mut self) {
        self.undo.truncate(self.undo_at + 1);
        if self.saved_at > self.undo_at {
            self.saved_at = usize::MAX;
        }
        self.undo.push((self.rope.clone(), self.cursor));
        self.undo_at = self.undo.len() - 1;
    }

    /// Replace the whole note for a vault move. One undo step returns the
    /// previous text. The caret and scroll stay, clamped to the new document.
    pub fn splice_document(&mut self, text: &str) {
        self.snapshot();
        self.rope = Rope::from(text);
        let len = self.rope.len_chars();
        self.cursor = self.cursor.min(len);
        if let Some(anchor) = self.visual_anchor {
            self.visual_anchor = Some(anchor.min(len));
        }
        self.undo.push((self.rope.clone(), self.cursor));
        self.undo_at = self.undo.len() - 1;
        self.dirty = self.differs_from_save();
        self.sync_col();
    }

    fn handle_insert(&mut self, key: Key) -> Action {
        match key {
            Key::Esc => {
                self.mode = Mode::Normal;
                if self.cursor > 0 && !self.at_line_start() {
                    let ch = self.char_at(self.cursor.saturating_sub(1));
                    if ch != Some('\n') {
                        self.cursor -= 1;
                    }
                }
                self.sync_col();
                Action::None
            }
            Key::Enter => {
                self.insert_str("\n");
                Action::None
            }
            Key::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.rope.remove(self.cursor..self.cursor + 1);
                    self.dirty = true;
                    self.sync_col();
                }
                Action::None
            }
            Key::Delete => {
                if self.cursor < self.rope.len_chars() {
                    self.rope.remove(self.cursor..self.cursor + 1);
                    self.dirty = true;
                    self.sync_col();
                }
                Action::None
            }
            Key::Char(c) => {
                let wiki = c == '[' && self.char_at(self.cursor.saturating_sub(1)) == Some('[');
                self.insert_str(&c.to_string());
                if wiki {
                    Action::WikiPicker
                } else {
                    Action::None
                }
            }
            Key::Tab => {
                self.insert_str("  ");
                Action::None
            }
            Key::Left => {
                self.move_left_insert();
                Action::None
            }
            Key::Right => {
                self.move_right_insert();
                Action::None
            }
            Key::Up => {
                self.move_vert_insert(-1);
                Action::None
            }
            Key::Down => {
                self.move_vert_insert(1);
                Action::None
            }
            Key::Home => {
                self.cursor = self.line_start(self.cursor_line_col().0);
                self.sync_col();
                Action::None
            }
            Key::End => {
                self.cursor = self.line_insert_end(self.cursor_line_col().0);
                self.sync_col();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn handle_normal(&mut self, key: Key) -> Action {
        match (self.pending, key) {
            (Pending::Register, Key::Char(c)) if c.is_ascii_alphabetic() => {
                self.pending_register = Some(c);
                self.pending = Pending::None;
                return Action::None;
            }
            (Pending::Mark, Key::Char(c)) if c.is_ascii_lowercase() => {
                self.marks.insert(c, self.cursor);
                self.pending = Pending::None;
                return Action::None;
            }
            (Pending::Jump, Key::Char(c)) if c.is_ascii_lowercase() => {
                if let Some(&pos) = self.marks.get(&c) {
                    self.cursor = pos.min(self.rope.len_chars());
                    self.sync_col();
                }
                self.pending = Pending::None;
                return Action::None;
            }
            (Pending::G, Key::Char('g')) => {
                self.pending = Pending::None;
                self.go_line(1);
                return Action::None;
            }
            (Pending::G, Key::Char('f')) => {
                self.pending = Pending::None;
                self.take_count();
                return Action::FollowLink { from_gf: true };
            }
            (Pending::G, Key::Char('x')) => {
                self.pending = Pending::None;
                self.take_count();
                return Action::OpenExternal;
            }
            (Pending::D, Key::Char('d')) => {
                self.pending = Pending::None;
                let n = self.take_count();
                self.delete_lines(n);
                return Action::None;
            }
            (Pending::Y, Key::Char('y')) => {
                self.pending = Pending::None;
                let n = self.take_count();
                return self.yank_lines(n);
            }
            (Pending::D, key) => {
                self.pending = Pending::None;
                if let Some(end) = self.motion_end(key) {
                    self.delete_range(self.cursor.min(end), self.cursor.max(end), false);
                }
                return Action::None;
            }
            (Pending::Y, key) => {
                self.pending = Pending::None;
                if let Some(end) = self.motion_end(key) {
                    return self.yank_range(self.cursor.min(end), self.cursor.max(end), false);
                }
                return Action::None;
            }
            (Pending::G, _) => {
                self.pending = Pending::None;
            }
            _ => {}
        }

        match key {
            Key::Char(c) if c.is_ascii_digit() && (c != '0' || self.count > 0) => {
                self.count = self
                    .count
                    .saturating_mul(10)
                    .saturating_add((c as u8 - b'0') as usize);
                Action::None
            }
            Key::Char('"') => {
                self.pending = Pending::Register;
                Action::None
            }
            Key::Char('m') => {
                self.pending = Pending::Mark;
                Action::None
            }
            Key::Char('`') => {
                self.pending = Pending::Jump;
                Action::None
            }
            Key::Char('g') => {
                self.pending = Pending::G;
                Action::None
            }
            Key::Char('d') => {
                self.pending = Pending::D;
                Action::None
            }
            Key::Char('y') => {
                self.pending = Pending::Y;
                Action::None
            }
            Key::Char('i') => {
                self.take_count();
                self.snapshot();
                self.mode = Mode::Insert;
                Action::None
            }
            Key::Char('a') => {
                self.take_count();
                self.snapshot();
                if self.cursor < self.rope.len_chars() && self.char_at(self.cursor) != Some('\n') {
                    self.cursor += 1;
                }
                self.mode = Mode::Insert;
                Action::None
            }
            Key::Char('o') => {
                self.take_count();
                self.snapshot();
                let end = self.line_break_idx(self.cursor_line_col().0);
                self.cursor = end;
                self.insert_str("\n");
                self.mode = Mode::Insert;
                Action::None
            }
            Key::Char('O') => {
                self.take_count();
                self.snapshot();
                let start = self.line_start(self.cursor_line_col().0);
                self.cursor = start;
                self.insert_str("\n");
                self.cursor = start;
                self.mode = Mode::Insert;
                Action::None
            }
            Key::Char('v') => {
                self.take_count();
                self.visual_anchor = Some(self.cursor);
                self.visual_line = false;
                self.mode = Mode::Visual;
                Action::None
            }
            Key::Char('V') => {
                self.take_count();
                self.visual_anchor = Some(self.cursor);
                self.visual_line = true;
                self.mode = Mode::Visual;
                Action::None
            }
            Key::Char('p') => {
                self.paste(false);
                Action::None
            }
            Key::Char('P') => {
                self.paste(true);
                Action::None
            }
            Key::Char('u') => {
                self.undo();
                Action::None
            }
            Key::Ctrl('r') => {
                self.redo();
                Action::None
            }
            Key::Char('G') => {
                let n = self.count;
                self.count = 0;
                if n == 0 {
                    self.go_line(self.line_count());
                } else {
                    self.go_line(n);
                }
                Action::None
            }
            Key::Char('/') => {
                self.mode = Mode::Search;
                self.clear_cmdline();
                Action::None
            }
            Key::Char(':') => {
                self.mode = Mode::Command;
                self.clear_cmdline();
                Action::None
            }
            Key::Char('n') => {
                self.find_next(true);
                Action::None
            }
            Key::Char('N') => {
                self.find_next(false);
                Action::None
            }
            Key::Enter => Action::FollowLink { from_gf: false },
            other => {
                let times = self.take_count();
                for _ in 0..times {
                    self.apply_motion_key(other);
                }
                Action::None
            }
        }
    }

    fn handle_visual(&mut self, key: Key) -> Action {
        match key {
            Key::Esc => {
                self.mode = Mode::Normal;
                self.visual_anchor = None;
                Action::None
            }
            Key::Char('d') => {
                let (a, b, linewise) = self.visual_range();
                self.delete_range(a, b, linewise);
                self.mode = Mode::Normal;
                self.visual_anchor = None;
                Action::None
            }
            Key::Char('y') => {
                let (a, b, linewise) = self.visual_range();
                let action = self.yank_range(a, b, linewise);
                self.mode = Mode::Normal;
                self.visual_anchor = None;
                action
            }
            other => {
                self.apply_motion_key(other);
                Action::None
            }
        }
    }

    fn handle_command(&mut self, key: Key) -> Action {
        if let Key::Enter = key {
            let cmd = self.cmdline.trim().to_string();
            self.clear_cmdline();
            self.mode = Mode::Normal;
            return self.run_command(&cmd);
        }
        self.edit_cmdline(key);
        Action::None
    }

    fn handle_search(&mut self, key: Key) -> Action {
        if let Key::Enter = key {
            self.search = self.cmdline.clone();
            self.clear_cmdline();
            self.mode = Mode::Normal;
            self.find_next(true);
            return Action::None;
        }
        self.edit_cmdline(key);
        Action::None
    }

    /// Shared caret for `:` and `/`. Esc on either leaves the mode.
    fn edit_cmdline(&mut self, key: Key) {
        match key {
            Key::Esc => {
                self.mode = Mode::Normal;
                self.clear_cmdline();
            }
            Key::Backspace => {
                if self.cmdline.is_empty() {
                    self.mode = Mode::Normal;
                    self.clear_cmdline();
                } else {
                    line_backspace(&mut self.cmdline, &mut self.cmdline_cursor);
                }
            }
            Key::Delete => line_delete(&mut self.cmdline, &mut self.cmdline_cursor),
            Key::Left => line_left(&mut self.cmdline_cursor),
            Key::Right => line_right(&self.cmdline, &mut self.cmdline_cursor),
            Key::Home | Key::Up => line_home(&mut self.cmdline_cursor),
            Key::End | Key::Down => line_end(&self.cmdline, &mut self.cmdline_cursor),
            Key::Char(c) => line_insert(&mut self.cmdline, &mut self.cmdline_cursor, c),
            _ => {}
        }
    }

    fn run_command(&mut self, cmd: &str) -> Action {
        let mut parts = cmd.split_whitespace();
        match parts.next().unwrap_or("") {
            "w" | "write" => Action::Save,
            "q" | "quit" => Action::Quit,
            "q!" => Action::QuitForce,
            "wq" | "x" => Action::SaveQuit,
            "e" | "edit" => match parts.next() {
                Some(p) => Action::Open(p.to_string()),
                None => Action::Error("E32: No file name".into()),
            },
            "help" => Action::Help,
            "daily" => Action::Daily,
            "ai" => {
                let rest: Vec<&str> = parts.collect();
                match rest.first().copied() {
                    None => Action::AiToggle,
                    Some("on") if rest.len() == 1 => Action::AiOn,
                    Some("off") if rest.len() == 1 => Action::AiOff,
                    Some("provider") => {
                        Action::AiProvider(rest.get(1).copied().unwrap_or("").into())
                    }
                    Some("key") => {
                        if rest.len() == 1 {
                            Action::AiKey(None)
                        } else {
                            Action::AiKey(Some(rest[1..].join(" ")))
                        }
                    }
                    Some("model") => {
                        if rest.len() == 1 {
                            Action::AiModel(None)
                        } else {
                            Action::AiModel(Some(rest[1..].join(" ")))
                        }
                    }
                    _ => Action::AiPrompt(rest.join(" ")),
                }
            }
            "git" => match parts.next() {
                None | Some("status") => Action::Git(GitOp::Status),
                Some("pull") => Action::Git(GitOp::Pull),
                Some("push") => Action::Git(GitOp::Push),
                Some("commit") => Action::Git(GitOp::Commit),
                Some(other) => Action::Error(format!(
                    "unknown git subcommand: {other} (pull|push|commit)"
                )),
            },
            "" => Action::None,
            other => Action::Error(format!("E492: Not an editor command: {other}")),
        }
    }

    fn apply_motion_key(&mut self, key: Key) {
        match key {
            Key::Char('h') | Key::Left => self.move_left(),
            Key::Char('l') | Key::Right => self.move_right(),
            Key::Char('j') | Key::Down => self.move_vert(1),
            Key::Char('k') | Key::Up => self.move_vert(-1),
            Key::Char('0') | Key::Home => {
                self.cursor = self.line_start(self.cursor_line_col().0);
                self.sync_col();
            }
            Key::Char('$') | Key::End => {
                self.cursor = self.line_last_char(self.cursor_line_col().0);
                self.sync_col();
            }
            Key::Char('w') => self.word_forward(),
            Key::Char('b') => self.word_back(),
            Key::Char('e') => self.word_end(),
            Key::PageDown => self.move_vert(10),
            Key::PageUp => self.move_vert(-10),
            _ => {}
        }
    }

    fn motion_end(&mut self, key: Key) -> Option<usize> {
        let start = self.cursor;
        self.apply_motion_key(key);
        let end = self.cursor;
        self.cursor = start;
        if start == end {
            None
        } else {
            Some(end)
        }
    }

    fn insert_str(&mut self, s: &str) {
        self.rope.insert(self.cursor, s);
        self.cursor += s.chars().count();
        self.dirty = true;
        self.sync_col();
    }

    fn char_at(&self, i: usize) -> Option<char> {
        if i >= self.rope.len_chars() {
            None
        } else {
            Some(self.rope.char(i))
        }
    }

    fn at_line_start(&self) -> bool {
        let (line, col) = self.cursor_line_col();
        let _ = line;
        col == 0
    }

    fn line_start(&self, line: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        self.rope.line_to_char(line)
    }

    fn line_break_idx(&self, line: usize) -> usize {
        if line + 1 >= self.rope.len_lines() {
            self.rope.len_chars()
        } else {
            self.rope.line_to_char(line + 1)
        }
    }

    fn line_last_char(&self, line: usize) -> usize {
        let start = self.line_start(line);
        let brk = self.line_break_idx(line);
        if brk > start && self.char_at(brk - 1) == Some('\n') {
            if brk - 1 > start {
                brk - 2
            } else {
                start
            }
        } else if brk > start {
            brk - 1
        } else {
            start
        }
    }

    fn sync_col(&mut self) {
        let (_, col) = self.cursor_line_col();
        self.preferred_col = col;
    }

    fn move_left(&mut self) {
        if self.cursor > 0 && self.char_at(self.cursor - 1) != Some('\n') {
            self.cursor -= 1;
            self.sync_col();
        }
    }

    fn move_right(&mut self) {
        let (line, _) = self.cursor_line_col();
        let last = self.line_last_char(line);
        if self.cursor < last {
            self.cursor += 1;
            self.sync_col();
        }
    }

    fn move_vert(&mut self, delta: i32) {
        let (line, _) = self.cursor_line_col();
        let dest = (line as i32 + delta).clamp(0, self.line_count() as i32 - 1) as usize;
        let start = self.line_start(dest);
        let last = self.line_last_char(dest);
        let max_col = last.saturating_sub(start);
        let col = self.preferred_col.min(max_col);
        self.cursor = start + col;
    }

    /// Caret may sit after the last character (the insert point at EOL/EOF).
    fn line_insert_end(&self, line: usize) -> usize {
        let start = self.line_start(line);
        let brk = self.line_break_idx(line);
        if brk > start && self.char_at(brk - 1) == Some('\n') {
            brk - 1
        } else {
            brk
        }
    }

    fn move_left_insert(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.sync_col();
        }
    }

    fn move_right_insert(&mut self) {
        if self.cursor < self.rope.len_chars() {
            self.cursor += 1;
            self.sync_col();
        }
    }

    fn move_vert_insert(&mut self, delta: i32) {
        let (line, _) = self.cursor_line_col();
        let dest = (line as i32 + delta).clamp(0, self.line_count() as i32 - 1) as usize;
        let start = self.line_start(dest);
        let end = self.line_insert_end(dest);
        let max_col = end.saturating_sub(start);
        let col = self.preferred_col.min(max_col);
        self.cursor = start + col;
    }

    /// Insert `s` at the caret (used by the `[[` wiki picker).
    pub fn insert_text(&mut self, s: &str) {
        self.insert_str(s);
    }

    /// Insert `s` at the caret as its own undo step (clipboard image, snippets).
    pub fn insert_snippet(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.follow_caret = true;
        self.snapshot();
        self.insert_str(s);
    }

    /// Drop a paste at the caret. A note keeps newlines. `:` and `/` stay one line.
    /// Returns false when the paste had no characters left after stripping controls.
    pub fn paste_text(&mut self, raw: &str) -> bool {
        let multiline = !matches!(self.mode, Mode::Command | Mode::Search);
        let text = sanitize_paste(raw, multiline);
        if text.is_empty() {
            return false;
        }
        if self.mode == Mode::Visual {
            self.mode = Mode::Normal;
            self.visual_anchor = None;
            self.visual_line = false;
        }
        if multiline {
            self.insert_snippet(&text);
        } else {
            line_insert_str(&mut self.cmdline, &mut self.cmdline_cursor, &text);
        }
        true
    }

    fn is_word(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    fn word_forward(&mut self) {
        let len = self.rope.len_chars();
        if self.cursor >= len {
            return;
        }
        let c = self.rope.char(self.cursor);
        if Self::is_word(c) {
            while self.cursor < len && Self::is_word(self.rope.char(self.cursor)) {
                self.cursor += 1;
            }
        } else if !c.is_whitespace() {
            while self.cursor < len {
                let ch = self.rope.char(self.cursor);
                if ch.is_whitespace() || Self::is_word(ch) {
                    break;
                }
                self.cursor += 1;
            }
        }
        while self.cursor < len && self.rope.char(self.cursor).is_whitespace() {
            self.cursor += 1;
        }
        self.sync_col();
    }

    fn word_back(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.cursor -= 1;
        while self.cursor > 0 && self.rope.char(self.cursor).is_whitespace() {
            self.cursor -= 1;
        }
        if self.cursor == 0 {
            self.sync_col();
            return;
        }
        let word = Self::is_word(self.rope.char(self.cursor));
        while self.cursor > 0 {
            let prev = self.rope.char(self.cursor - 1);
            if prev.is_whitespace() {
                break;
            }
            if Self::is_word(prev) != word {
                break;
            }
            self.cursor -= 1;
        }
        self.sync_col();
    }

    fn word_end(&mut self) {
        let len = self.rope.len_chars();
        if self.cursor + 1 < len {
            self.cursor += 1;
        }
        while self.cursor < len && self.rope.char(self.cursor).is_whitespace() {
            self.cursor += 1;
        }
        if self.cursor >= len {
            self.cursor = len.saturating_sub(1);
            self.sync_col();
            return;
        }
        let word = Self::is_word(self.rope.char(self.cursor));
        while self.cursor + 1 < len {
            let next = self.rope.char(self.cursor + 1);
            if next.is_whitespace() {
                break;
            }
            if Self::is_word(next) != word {
                break;
            }
            self.cursor += 1;
        }
        self.sync_col();
    }

    fn store_yank(&mut self, yank: Yank) {
        if let Some(name) = self.pending_register.take() {
            self.registers.insert(name, yank.clone());
        }
        self.unnamed = yank;
    }

    fn yank_range(&mut self, a: usize, b: usize, linewise: bool) -> Action {
        let a = a.min(self.rope.len_chars());
        let b = b.min(self.rope.len_chars()).max(a);
        let text = self.rope.slice(a..b).to_string();
        let copy = if text.is_empty() {
            Action::None
        } else {
            Action::CopyClipboard(text.clone())
        };
        self.store_yank(Yank { text, linewise });
        copy
    }

    fn delete_range(&mut self, a: usize, b: usize, linewise: bool) {
        let a = a.min(self.rope.len_chars());
        let b = b.min(self.rope.len_chars()).max(a);
        if a == b {
            return;
        }
        self.snapshot();
        let text = self.rope.slice(a..b).to_string();
        self.store_yank(Yank { text, linewise });
        self.rope.remove(a..b);
        self.cursor = a.min(self.rope.len_chars());
        self.dirty = true;
        self.sync_col();
    }

    fn delete_lines(&mut self, n: usize) {
        let line = self.cursor_line_col().0;
        let start = self.line_start(line);
        let end_line = (line + n).min(self.line_count());
        let end = if end_line >= self.line_count() {
            self.rope.len_chars()
        } else {
            self.line_start(end_line)
        };
        self.delete_range(start, end, true);
    }

    fn yank_lines(&mut self, n: usize) -> Action {
        let line = self.cursor_line_col().0;
        let start = self.line_start(line);
        let end_line = (line + n).min(self.line_count());
        let end = if end_line >= self.line_count() {
            self.rope.len_chars()
        } else {
            self.line_start(end_line)
        };
        self.yank_range(start, end, true)
    }

    fn paste(&mut self, before: bool) {
        let yank = self
            .pending_register
            .and_then(|n| self.registers.get(&n).cloned())
            .unwrap_or_else(|| self.unnamed.clone());
        self.pending_register = None;
        if yank.text.is_empty() {
            return;
        }
        self.snapshot();
        if yank.linewise {
            let line = self.cursor_line_col().0;
            let idx = if before {
                self.line_start(line)
            } else {
                self.line_break_idx(line)
            };
            self.cursor = idx;
            let mut text = yank.text;
            if !text.ends_with('\n') {
                text.push('\n');
            }
            self.rope.insert(self.cursor, &text);
            self.dirty = true;
        } else {
            if !before && self.cursor < self.rope.len_chars() {
                self.cursor += 1;
            }
            self.rope.insert(self.cursor, &yank.text);
            self.cursor += yank.text.chars().count();
            self.dirty = true;
        }
        self.sync_col();
    }

    fn visual_range(&self) -> (usize, usize, bool) {
        let anchor = self.visual_anchor.unwrap_or(self.cursor);
        let (mut a, mut b) = if anchor <= self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        };
        if self.visual_line {
            a = self.line_start(self.rope.char_to_line(a.min(self.rope.len_chars())));
            let bline = self.rope.char_to_line(b.min(self.rope.len_chars()));
            b = self.line_break_idx(bline);
            (a, b, true)
        } else {
            if b < self.rope.len_chars() {
                b += 1;
            }
            (a, b, false)
        }
    }

    fn undo(&mut self) {
        if self.undo_at == 0 {
            return;
        }
        self.undo_at -= 1;
        let (rope, cursor) = self.undo[self.undo_at].clone();
        self.rope = rope;
        self.cursor = cursor.min(self.rope.len_chars());
        self.dirty = self.differs_from_save();
        self.sync_col();
    }

    fn redo(&mut self) {
        if self.undo_at + 1 >= self.undo.len() {
            return;
        }
        self.undo_at += 1;
        let (rope, cursor) = self.undo[self.undo_at].clone();
        self.rope = rope;
        self.cursor = cursor.min(self.rope.len_chars());
        self.dirty = self.differs_from_save();
        self.sync_col();
    }

    fn differs_from_save(&self) -> bool {
        match self.undo.get(self.saved_at) {
            Some((rope, _)) => rope != &self.rope,
            None => true,
        }
    }

    fn find_next(&mut self, forward: bool) {
        if self.search.is_empty() {
            return;
        }
        let hay = self.text();
        let needle = &self.search;
        if forward {
            let from = self.cursor.saturating_add(1).min(hay.chars().count());
            let byte_from = hay
                .char_indices()
                .nth(from)
                .map(|(b, _)| b)
                .unwrap_or(hay.len());
            if let Some(found) = hay[byte_from..].find(needle) {
                self.cursor = hay[..byte_from + found].chars().count();
            } else if let Some(found) = hay.find(needle) {
                self.cursor = hay[..found].chars().count();
            }
        } else {
            let prefix: String = hay.chars().take(self.cursor).collect();
            if let Some(found) = prefix.rfind(needle) {
                self.cursor = prefix[..found].chars().count();
            } else if let Some(found) = hay.rfind(needle) {
                self.cursor = hay[..found].chars().count();
            }
        }
        self.sync_col();
    }
}

impl Editor {
    pub fn visual_highlight(&self) -> Option<(usize, usize)> {
        if self.mode != Mode::Visual {
            return None;
        }
        let (a, b, _) = self.visual_range();
        Some((a, b))
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.visual_highlight()?;
        if a >= b {
            return None;
        }
        Some(self.rope.slice(a..b).to_string())
    }

    pub fn replace_range(&mut self, a: usize, b: usize, text: &str) {
        let a = a.min(self.rope.len_chars());
        let b = b.min(self.rope.len_chars()).max(a);
        self.snapshot();
        if a < b {
            self.rope.remove(a..b);
        }
        self.cursor = a;
        if !text.is_empty() {
            self.insert_str(text);
        } else {
            self.dirty = true;
            self.sync_col();
        }
        self.mode = Mode::Normal;
        self.visual_anchor = None;
    }
}

#[cfg(test)]
mod tests;
