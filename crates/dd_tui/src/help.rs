use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};

use crate::theme::AppTheme;

fn wrap_to_lines(text: &str, width: usize) -> Vec<String> {
    let w = width.max(1);
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current = word.to_string();
        } else {
            let with_space = format!("{current} {word}");
            if with_space.chars().count() <= w {
                current = with_space;
                continue;
            }
            out.push(current);
            current = word.to_string();
        }
        if current.chars().count() > w {
            let chars: Vec<char> = current.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let end = (i + w).min(chars.len());
                out.push(chars[i..end].iter().collect());
                i = end;
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

pub fn build_help_text(theme: &AppTheme, width: usize) -> Text<'static> {
    let h_style = Style::default()
        .fg(theme.modal_header)
        .add_modifier(Modifier::BOLD);
    let k_style = Style::default().fg(theme.text_active_focus);
    let div_style = Style::default().fg(theme.text_secondary);
    const KEY_COL: usize = 22;

    fn add_section(
        lines: &mut Vec<Line<'static>>,
        title: &'static str,
        items: &[(&'static str, &'static str)],
        h_style: Style,
        k_style: Style,
        div_style: Style,
        width: usize,
    ) {
        lines.push(Line::from(Span::styled(title.to_string(), h_style)));
        lines.push(Line::from(""));
        for (k, a) in items {
            let prefix = format!("  • {k:<18}");
            let chunks = wrap_to_lines(a, width.saturating_sub(KEY_COL));
            for (i, chunk) in chunks.iter().enumerate() {
                if i == 0 {
                    lines.push(Line::from(vec![
                        Span::styled(prefix.clone(), k_style),
                        Span::raw(chunk.clone()),
                    ]));
                } else {
                    lines.push(Line::from(Span::raw(format!(
                        "{}{chunk}",
                        " ".repeat(KEY_COL)
                    ))));
                }
            }
        }
        lines.push(Line::from(""));
        let rule = "─".repeat(width.saturating_sub(4).clamp(12, 50));
        lines.push(Line::from(Span::styled(format!("  {rule}"), div_style)));
        lines.push(Line::from(""));
    }

    let mut lines = Vec::new();
    add_section(
        &mut lines,
        "Global",
        &[
            (
                "F1",
                "Open/close Settings (themes, editor, window, AI, keymap, and this help)",
            ),
            ("Ctrl+Q", "Quit"),
            ("Tab", "Focus tree → editor → preview"),
            (
                "gf / Enter",
                "Follow [[wikilink]] or local markdown link under the caret",
            ),
            ("Ctrl+O / Ctrl+I", "Jump list back / forward"),
            ("<Space>p", "Toggle markdown preview"),
            ("<Space>P", "Read the preview full-screen"),
            ("<Space>ff", "File finder"),
            ("<Space>sg", "Content search (FTS)"),
            ("<Space>tg", "Tag search"),
            ("<Space>bl", "Backlinks for the open note"),
            ("<Space>bm", "Link map: outgoing links and backlinks"),
            ("<Space>g", "Local link graph for the open note"),
            ("Link health", "Unresolved links, ambiguous names, orphans"),
            (
                "<Space>vv",
                "Vault picker from any pane (d removes from the list)",
            ),
            ("<Space>nd", "Open today's daily note"),
            ("<Space><Space>", "Command palette"),
            ("<Space>ai", "Cycle AI card (collapsed / chat / full)"),
            (":ai on|off|<prompt>", "Enable, disable, or prompt the AI"),
            (
                ":ai provider",
                "spacexai, openrouter, ollama (local), openai, grok-cli, llm",
            ),
            (
                ":ai key / model",
                "Store an API key in ~/.config/ldnddev/ai.keys (0600) or set the model",
            ),
            ("<Space>z", "Focus mode (hide the tree)"),
            ("<Space>h", "Zen (editor only; keep header/footer)"),
            ("<Space>e", "Toggle the tree (explore)"),
            ("[[", "Wikilink picker (in INSERT)"),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    add_section(
        &mut lines,
        "Settings",
        &[
            ("F1 / Esc", "Close Settings (unsaved theme edits revert)"),
            (
                "Tab / Shift-Tab",
                "Next or previous section while Settings is open",
            ),
            (
                "[ / ]",
                "Previous or next section. The right side shows only that page",
            ),
            ("j/k or arrows", "Move the row. On Help, this scrolls"),
            ("Enter", "Apply the highlighted row, or edit a color's hex"),
            ("e", "Edit colors for the applied theme"),
            ("Y / S", "Save the theme (hex edits are overrides)"),
            ("t", "Toggle save target local ↔ global"),
            ("R", "Reset the color editor to the built-in palette"),
            ("PgUp / PgDn", "Scroll this sheet"),
            ("Wheel", "Scroll this sheet"),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    add_section(
        &mut lines,
        "Vault tree",
        &[
            ("j/k or arrows", "Move one row"),
            ("l / Right", "Expand a folder, or select its first child"),
            ("h / Left", "Collapse a folder, or select its parent"),
            ("Enter", "Open a file, or expand a folder"),
            ("g / G", "First / last row"),
            ("/", "Filter names and paths. Esc restores the tree"),
            ("a", "New file in the selected folder, or beside a file"),
            ("r", "Rename the selected path"),
            ("d", "Delete the selected path (confirm)"),
            ("m", "Move the selected file"),
            ("Esc", "Leave the tree"),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    add_section(
        &mut lines,
        "Editor (vim-flavored)",
        &[
            ("h j k l", "Move"),
            ("w b e  0 $  gg G", "Words / line / file"),
            ("i a o O", "Insert"),
            ("v V", "Visual / linewise"),
            (
                "dd yy p P",
                "Delete / yank / paste (y and yy copy to the system clipboard)",
            ),
            ("u  Ctrl+R", "Undo / redo"),
            ("/ n N", "Search"),
            ("m{a-z}  `{a-z}", "Marks"),
            ("\"{a-z}", "Register prefix"),
            (":w :q :wq :q! :e", "Write / quit / open"),
            (
                ":git pull|push|commit",
                "Pull; push stages all + commit message if dirty, then push; commit only",
            ),
            (":daily", "Open today's daily note"),
            ("gf  Enter", "Follow wikilink / markdown link"),
            (
                "gx  Ctrl+Enter  Ctrl+click",
                "Open the link in its default app",
            ),
            ("Ctrl+S", "Save"),
            (
                "Ctrl+V",
                "Paste text at the caret, or an image into assets/",
            ),
            ("Esc", "Back to NORMAL"),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    add_section(
        &mut lines,
        "Preview",
        &[
            ("<Space>p", "Show / hide the preview pane"),
            ("<Space>P", "Expand the preview over the body"),
            ("j/k", "Scroll, or move the reading cursor"),
            ("v  y", "In reading view, select rows and copy them"),
            ("Ctrl+Enter  Ctrl+click", "Open the link in its default app"),
            ("Esc", "Leave reading view"),
            ("g / G", "Top / bottom"),
            ("Click [[link]]", "Follow wikilink in the preview"),
            (
                "```mermaid",
                "Flowchart, sequence, and pie draw as boxes in the preview",
            ),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    add_section(
        &mut lines,
        "Mouse",
        &[
            (
                "Wheel",
                "Scroll the pane or the settings sheet under the cursor",
            ),
            ("Click pane", "Focus tree, editor, or preview"),
            ("Click tree row", "Select"),
            ("Double-click", "Open a file or enter a folder"),
            ("Click editor", "Place the caret"),
            ("Drag in editor", "Visual select (gutter = linewise)"),
            (
                "Drag pane border",
                "Resize tree | editor or editor / preview",
            ),
        ],
        h_style,
        k_style,
        div_style,
        width,
    );
    lines.push(Line::from(Span::styled("Notes", h_style)));
    lines.push(Line::from(""));
    let note = "Create a vault with c, or open one with o. n starts a note. t opens today's note. Ctrl+S saves. ± in the title means unsaved. Undo back to the last save and the mark clears. Space s g searches the text. Enter opens the matching passage. Ctrl+O returns. gf follows a link. An exact path opens that note. A name shared by two notes asks which one. Space a i opens AI. It stays off until you enable it, and the off state does not cover the page. F1 opens Settings. y saves, R reverts, and t chooses where the theme is written.";
    for chunk in wrap_to_lines(note, width.saturating_sub(2)) {
        lines.push(Line::from(Span::raw(format!("  {chunk}"))));
    }
    Text::from(lines)
}
