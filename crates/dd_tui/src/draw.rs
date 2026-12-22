use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, Modal, Pane, PreviewCache, PromptKind, TextLine};
use crate::help::build_help_text;
use crate::toasts::render_toasts;
use crate::tree::{middle_ellipsis, tree_title_text, VisibleRow};
use dd_vault_core::{focused_tree_cols, NodeKind};

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.move_rows.clear();
    app.modal_line = TextLine::default();
    app.cmd_line = TextLine::default();
    app.ai_line = TextLine::default();
    app.hex_line = TextLine::default();
    app.settings_nav_area = Rect::default();
    frame.render_widget(Block::default().style(app.theme.app_shell), frame.area());

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(frame.area());

    render_header(frame, app, root[0]);
    render_body(frame, app, root[1]);

    let footer = Paragraph::new(app.footer_hint(root[2].width)).style(app.theme.app_shell);
    frame.render_widget(footer, root[2]);
    if app.is_busy() {
        render_busy_footer(frame, app, root[2]);
    }

    if app.show_theme {
        render_settings(frame, app, root[1]);
    }

    if matches!(app.modal, Some(Modal::VaultPicker { .. })) {
        render_vault_picker(frame, app);
    } else if matches!(app.modal, Some(Modal::Prompt { .. })) {
        render_prompt(frame, app);
    } else if matches!(app.modal, Some(Modal::Confirm { .. })) {
        render_confirm(frame, app);
    } else if matches!(app.modal, Some(Modal::Finder { .. })) {
        render_finder(frame, app);
    } else if matches!(app.modal, Some(Modal::MoveTo { .. })) {
        render_move(frame, app);
    } else if matches!(app.modal, Some(Modal::Notice { .. })) {
        render_notice(frame, app);
    } else if matches!(app.modal, Some(Modal::Palette { .. })) {
        render_palette(frame, app);
    } else if matches!(app.modal, Some(Modal::LocalGraph { .. })) {
        render_local_graph(frame, app);
    }

    let lift = if !app.ai_layout_visible() {
        0
    } else {
        match app.ai.size {
            crate::ai::AiSize::Collapsed => 4,
            crate::ai::AiSize::Chat => 13,
            crate::ai::AiSize::Full => 0,
        }
    };
    render_toasts(app, frame, frame.area(), lift);
}

fn render_ai_overlay(frame: &mut Frame, app: &mut App, body: Rect) {
    use crate::ai::AiSize;
    if app.ai.size == AiSize::Collapsed && !app.ai.settings.enabled {
        app.ai.area = Rect::default();
        return;
    }
    let (w, h) = match app.ai.size {
        AiSize::Collapsed => (22u16, 3u16),
        AiSize::Chat => (40u16, 12u16),
        AiSize::Full => return,
    };
    let width = w.min(body.width.saturating_sub(1)).max(12);
    let height = h.min(body.height.saturating_sub(1)).max(3);
    let rect = Rect {
        x: body.x + body.width.saturating_sub(width + 1),
        y: body.y + body.height.saturating_sub(height),
        width,
        height,
    };
    render_ai_panel(frame, app, rect);
}

fn render_ai_panel(frame: &mut Frame, app: &mut App, area: Rect) {
    use crate::ai::AiSize;
    if area.width < 8 || area.height < 3 {
        app.ai.area = Rect::default();
        return;
    }
    app.ai.area = area;
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(app.ai.title())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(if app.ai.expanded() {
            app.theme.border_active
        } else {
            app.theme.border_default
        }))
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    if app.ai.size == AiSize::Collapsed {
        let badge = format!("{}  <Space>ai", app.ai.badge());
        frame.render_widget(
            Paragraph::new(badge).style(Style::default().fg(app.theme.text_secondary)),
            inner,
        );
        return;
    }
    let mut lines: Vec<Line> = app
        .ai
        .transcript
        .iter()
        .flat_map(|t| t.lines().map(|l| Line::from(l.to_string())))
        .collect();
    if !app.ai.stream.is_empty() {
        for l in app.ai.stream.lines() {
            lines.push(Line::from(Span::styled(
                l.to_string(),
                Style::default().fg(app.theme.info),
            )));
        }
    }
    let input_h = 1u16;
    let text_h = inner.height.saturating_sub(input_h);
    let vis = text_h as usize;
    let max_scroll = lines.len().saturating_sub(vis.max(1));
    if app.ai.scroll as usize > max_scroll {
        app.ai.scroll = max_scroll as u16;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((app.ai.scroll, 0))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );
    let hint = if app.ai.rx.is_some() {
        Line::from("Esc cancel")
    } else {
        if app.ai.expanded() {
            app.ai_line = TextLine {
                area: chunks[1],
                prefix: 2,
            };
        }
        caret_line("> ", &app.ai.draft, app.ai.draft_cursor, false)
    };
    frame.render_widget(
        Paragraph::new(hint).style(
            Style::default()
                .fg(app.theme.input_text_focus)
                .bg(app.theme.modal_background),
        ),
        chunks[1],
    );
}

fn render_busy_footer(frame: &mut Frame, app: &App, area: Rect) {
    let tick = crate::busy::now_ms();
    let mut spans = crate::busy::spans(tick, &app.theme);
    if let Some(kind) = app.busy_status() {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(kind, Style::default().fg(app.theme.info)));
    }
    spans.push(Span::raw(" "));
    frame.render_widget(
        Paragraph::new(Line::from(spans))
            .alignment(Alignment::Right)
            .style(Style::default().bg(app.theme.base_background)),
        area,
    );
}

fn render_header(frame: &mut Frame, app: &App, area: Rect) {
    let tick = crate::busy::now_ms();
    let mut title = vec![Span::styled(
        " dd_vault ",
        Style::default()
            .fg(app.theme.text_active_focus)
            .add_modifier(Modifier::BOLD),
    )];
    if app.is_busy() {
        title.push(Span::raw(" "));
        title.extend(crate::busy::spans(tick, &app.theme));
        title.push(Span::raw(" "));
    }
    let header_block = Block::default()
        .title(Line::from(title))
        .title_top(
            Line::from(Span::styled(
                app.vault_header_label(),
                Style::default().fg(app.theme.text_secondary),
            ))
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .style(app.theme.app_shell);
    frame.render_widget(header_block.clone(), area);
    if area.height >= 3 {
        let inner = header_block.inner(area);
        let quote = Paragraph::new(app.header_copy.as_str()).style(
            Style::default()
                .fg(app.theme.text_secondary)
                .bg(app.theme.base_background),
        );
        frame.render_widget(quote, inner);
    }
}

fn render_body(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width != app.body_width || app.pane != Pane::Tree {
        app.tree_hold = false;
    }
    app.body_width = area.width;
    let show_tree = app.tree_layout_visible();
    let right;
    if app.preview_read {
        app.tree_area = Rect::default();
        app.editor_area = Rect::default();
        app.preview_area = area;
        right = area;
    } else if show_tree {
        let auto = if area.width < 80 {
            (area.width / 3).clamp(12, 24)
        } else {
            (area.width / 4).clamp(18, 32)
        };
        let max_w = area.width.saturating_sub(20).max(12);
        let tree_width = if app.tree_split > 0 {
            app.tree_split.clamp(12, max_w)
        } else {
            auto.min(max_w)
        };
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(tree_width), Constraint::Min(0)])
            .split(area);
        app.tree_area = split[0];
        right = split[1];
    } else {
        app.tree_area = Rect::default();
        right = area;
    }
    let ai_full = app.ai.size == crate::ai::AiSize::Full && app.ai_layout_visible();
    let preview_rows = if app.preview_read {
        None
    } else if app.preview_layout_visible() && right.width > 0 {
        dd_vault_core::preview_split_rows(right.height, app.preview_split)
    } else {
        None
    };
    if app.preview_read {
        // `preview_area` already fills the body.
    } else if let Some(prev_h) = preview_rows {
        let cols = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(prev_h)])
            .split(right);
        app.editor_area = cols[0];
        app.preview_area = cols[1];
    } else {
        app.editor_area = right;
        app.preview_area = Rect::default();
    }
    app.preview_room = app.preview_area.height > 0;
    if app.pane == Pane::Preview && !app.preview_room {
        app.pane = Pane::Editor;
    }
    let tree_border = if app.pane == Pane::Tree {
        app.theme.border_active
    } else {
        app.theme.border_default
    };
    let editor_border = if app.pane == Pane::Editor {
        app.theme.border_active
    } else {
        app.theme.border_default
    };
    let preview_border = if app.pane == Pane::Preview {
        app.theme.border_active
    } else {
        app.theme.border_default
    };

    if app.editor_area.width > 0 {
        render_editor(frame, app, editor_border);
    }
    if app.preview_area.height > 0 {
        if ai_full {
            render_ai_panel(frame, app, app.preview_area);
        } else {
            render_preview(frame, app, preview_border);
        }
    }
    if show_tree && app.tree_area.width > 0 {
        let resting = app.tree_area.width;
        let widen = app.pane == Pane::Tree && app.widen_tree && !app.tree_hold;
        let drawn = focused_tree_cols(area.width, resting, widen).min(area.width);
        app.tree_area.width = drawn;
        if drawn > resting {
            frame.render_widget(Clear, app.tree_area);
        }
        paint_tree_pane(frame, app, tree_border);
    } else {
        app.tree_inner = Rect::default();
    }
    if !ai_full && app.ai_layout_visible() {
        render_ai_overlay(frame, app, area);
    } else if !app.ai_layout_visible() {
        app.ai.area = Rect::default();
    }
    if !show_tree
        && app.pane == Pane::Tree
        && !app.preview_read
        && !app.zen
        && !app.focus
        && app.vault.is_some()
        && area.width > 0
        && area.height > 0
    {
        let width = (area.width / 2).clamp(16, 28).min(area.width);
        app.tree_area = Rect {
            x: area.x,
            y: area.y,
            width,
            height: area.height,
        };
        frame.render_widget(Clear, app.tree_area);
        paint_tree_pane(frame, app, tree_border);
    }
}

fn paint_tree_pane(frame: &mut Frame, app: &mut App, tree_border: ratatui::style::Color) {
    let rows = app.tree.visible();
    let count = rows.iter().filter(|row| !row.root).count();
    let inner_w = app.tree_area.width.saturating_sub(2);
    let inner_h = app.tree_area.height.saturating_sub(2);
    let label_cols = tree_label_cols(inner_w, inner_h, rows.len());
    let tree_title = tree_title(app, count, &rows, label_cols, inner_w as usize);
    let tree_block = Block::default()
        .title(tree_title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(tree_border))
        .style(
            Style::default()
                .fg(app.theme.text_primary)
                .bg(app.theme.body_background),
        );
    let inner = tree_block.inner(app.tree_area);
    app.tree_inner = inner;
    frame.render_widget(tree_block, app.tree_area);
    let height = inner.height as usize;
    app.tree.ensure_visible(height);
    if app.vault.is_none() {
        let hint_style = Style::default().fg(app.theme.text_secondary);
        let lines: Vec<Line> = empty_vault_hint(inner.width)
            .into_iter()
            .map(|text| Line::from(Span::styled(text, hint_style)))
            .collect();
        frame.render_widget(Paragraph::new(lines), inner);
    } else {
        render_tree_rows(frame, app, inner, &rows, label_cols);
        if rows.len() > height && height > 0 {
            paint_scrollbar(
                frame,
                inner,
                app.tree.scroll,
                rows.len(),
                app.theme.scrollbar,
                app.theme.scrollbar_hover,
                app.theme.body_background,
            );
        }
    }
}

fn settings_top(title: &str, width: usize, edge: Style, title_style: Style) -> Line<'static> {
    let width = width.max(2);
    let inner = width - 2;
    let mut label = format!(" {title} ");
    if label.chars().count() > inner {
        label = label.chars().take(inner).collect();
    }
    let pad = inner - label.chars().count();
    Line::from(vec![
        Span::styled("┌", edge),
        Span::styled(label, title_style),
        Span::styled(format!("{}┐", "─".repeat(pad)), edge),
    ])
}

fn settings_bottom(width: usize, edge: Style) -> Line<'static> {
    let width = width.max(2);
    Line::from(Span::styled(format!("└{}┘", "─".repeat(width - 2)), edge))
}

fn settings_row(body: &str, width: usize, edge: Style, fill: Style) -> Line<'static> {
    let width = width.max(2);
    let inner = width - 2;
    let mut text: String = body.chars().take(inner).collect();
    let pad = inner - text.chars().count();
    text.push_str(&" ".repeat(pad));
    Line::from(vec![
        Span::styled("│", edge),
        Span::styled(text, fill),
        Span::styled("│", edge),
    ])
}

fn paint_settings_nav(frame: &mut Frame, app: &App, nav: Rect) {
    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(Style::default().fg(app.theme.border_default))
        .style(
            Style::default()
                .bg(app.theme.body_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(nav);
    frame.render_widget(block, nav);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let selected_style = Style::default()
        .fg(app.theme.text_active_focus)
        .bg(app.theme.selected_background);
    let idle = Style::default()
        .fg(app.theme.modal_text)
        .bg(app.theme.body_background);
    let width = inner.width as usize;
    let mut lines = Vec::new();
    for (index, label) in crate::settings::NAV.iter().enumerate() {
        let on = app.settings_nav == index as u8;
        let marker = if on { ">" } else { " " };
        let text: String = format!("{marker} {label}").chars().take(width).collect();
        let style = if on { selected_style } else { idle };
        lines.push(Line::from(Span::styled(text, style)));
    }
    frame.render_widget(
        Paragraph::new(lines).style(
            Style::default()
                .bg(app.theme.body_background)
                .fg(app.theme.modal_text),
        ),
        inner,
    );
}

fn paint_settings_lines(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    lines: Vec<Line<'static>>,
    selected_line: Option<usize>,
    hex_at: Option<usize>,
    hex_cols: u16,
) {
    if area.width == 0 || area.height == 0 {
        app.help_scroll_max = 0;
        app.help_scroll = 0;
        return;
    }
    let view_h = area.height as usize;
    let max_scroll = lines.len().saturating_sub(view_h) as u16;
    app.help_scroll_max = max_scroll;
    if app.settings_follow {
        if let Some(sel) = selected_line {
            let top = app.help_scroll as usize;
            if sel < top {
                app.help_scroll = sel as u16;
            } else if sel >= top + view_h {
                app.help_scroll = (sel + 1 - view_h) as u16;
            }
        }
        app.settings_follow = false;
    }
    if app.help_scroll > max_scroll {
        app.help_scroll = max_scroll;
    }
    if let Some(hex_at) = hex_at {
        let rel = hex_at as i32 - app.help_scroll as i32;
        if rel >= 0 && (rel as u16) < area.height {
            app.hex_line = TextLine {
                area: Rect {
                    x: area.x,
                    y: area.y.saturating_add(rel as u16),
                    width: 5u16.saturating_add(hex_cols).min(area.width.max(1)),
                    height: 1,
                },
                prefix: 5,
            };
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                Style::default()
                    .fg(app.theme.modal_text)
                    .bg(app.theme.modal_background),
            )
            .scroll((app.help_scroll, 0)),
        area,
    );
}

fn render_settings(frame: &mut Frame, app: &mut App, body: Rect) {
    use ldnddev_theme::{theme_editor_rows, PickerRow, ThemeEditorRow};
    if body.width == 0 || body.height == 0 {
        return;
    }
    let width = settings_sheet_width(body.width);
    let area = Rect {
        x: body.x + body.width.saturating_sub(width),
        y: body.y,
        width,
        height: body.height,
    };
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Settings ")
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if app.settings_jump_help {
        app.settings_nav = crate::settings::HELP;
        app.settings_row = 0;
        app.help_scroll = 0;
        app.settings_jump_help = false;
        app.settings_follow = false;
    }
    if app.settings_nav as usize >= crate::settings::NAV.len() {
        app.settings_nav = 0;
    }

    let nav_w = {
        let spare = inner.width.saturating_sub(8);
        if spare == 0 {
            1.min(inner.width)
        } else {
            14.min(spare).max(1)
        }
    };
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(nav_w), Constraint::Min(1)])
        .split(inner);
    let nav = cols[0];
    let page = cols[1];
    app.settings_nav_area = nav;

    let section = crate::settings::NAV
        .get(app.settings_nav as usize)
        .copied()
        .unwrap_or("Themes");
    paint_settings_nav(frame, app, nav);

    let title_h = u16::from(page.height > 0);
    let title_area = Rect {
        x: page.x,
        y: page.y,
        width: page.width,
        height: title_h,
    };
    let content = Rect {
        x: page.x,
        y: page.y.saturating_add(title_h),
        width: page.width,
        height: page.height.saturating_sub(title_h),
    };
    if title_h > 0 {
        let shown: String = section.chars().take(page.width as usize).collect();
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                shown,
                Style::default()
                    .fg(app.theme.modal_header)
                    .add_modifier(Modifier::BOLD),
            )))
            .style(
                Style::default()
                    .bg(app.theme.modal_background)
                    .fg(app.theme.modal_header),
            ),
            title_area,
        );
    }

    if app.settings_nav == crate::settings::HELP {
        let lines = build_help_text(&app.theme, content.width.max(1) as usize).lines;
        paint_settings_lines(frame, app, content, lines, None, None, 0);
        return;
    }
    if app.settings_nav != 0 {
        render_settings_page(frame, app, content);
        return;
    }

    let editor = app.theme_editor.clone();
    let picker = app.theme_picker.clone();
    let box_w = (content.width as usize).max(2);
    let name_w = box_w.saturating_sub(12).clamp(8, 22);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut selected_line = None;
    let mut hex_at = None;
    let mut hex_cols = 0u16;
    let rule = Style::default().fg(app.theme.border_default);
    let header = Style::default()
        .fg(app.theme.modal_header)
        .add_modifier(Modifier::BOLD);

    let (hint, actions) = if let Some(editor) = &editor {
        let target = editor.save_target.label();
        (
            "j/k move    Tab section".to_string(),
            format!("y Save    R Revert    t {target}"),
        )
    } else {
        (
            "j/k move    Tab section    Enter apply".to_string(),
            "y Save    R Revert    t target".to_string(),
        )
    };
    lines.push(Line::from(Span::styled(
        hint,
        Style::default().fg(app.theme.text_secondary),
    )));

    if let Some(editor) = &editor {
        hex_at = Some(lines.len());
        hex_cols = (editor.hex_draft.chars().count() as u16).saturating_add(1);
        if editor.editing_hex {
            lines.push(caret_line(
                "Hex: ",
                &editor.hex_draft,
                editor.hex_cursor,
                false,
            ));
        } else {
            lines.push(Line::from(format!(
                "Hex: {}   Enter edit",
                editor.hex_draft
            )));
        }
        let selected_style = Style::default()
            .fg(app.theme.text_active_focus)
            .bg(app.theme.selected_background);
        let idle = Style::default().fg(app.theme.modal_text);
        let mut open = false;
        for row in theme_editor_rows(&editor.fields) {
            match row {
                ThemeEditorRow::Header(name) => {
                    if open {
                        lines.push(settings_bottom(box_w, rule));
                    }
                    lines.push(Line::from(""));
                    lines.push(settings_top(name, box_w, rule, header));
                    open = true;
                }
                ThemeEditorRow::Color(idx) => {
                    if idx == editor.selected {
                        selected_line = Some(lines.len());
                    }
                    let field = editor.fields[idx];
                    let hex = editor
                        .palette
                        .get(field.key)
                        .map(|color| color.to_hex())
                        .unwrap_or_else(|| "#000000".into());
                    let cursor = if idx == editor.selected { ">" } else { " " };
                    let style = if idx == editor.selected {
                        selected_style
                    } else {
                        idle
                    };
                    lines.push(settings_row(
                        &format!("{cursor} {key:<name_w$} {hex}", key = field.key),
                        box_w,
                        rule,
                        style,
                    ));
                }
            }
        }
        if open {
            lines.push(settings_bottom(box_w, rule));
        }
    } else if let Some(picker) = &picker {
        lines.push(Line::from(""));
        lines.push(settings_top("Themes", box_w, rule, header));
        let selected_style = Style::default()
            .fg(app.theme.text_active_focus)
            .bg(app.theme.selected_background);
        let idle = Style::default().fg(app.theme.modal_text);
        for (idx, row) in picker.rows.iter().enumerate() {
            if idx == picker.selected {
                selected_line = Some(lines.len());
            }
            let (label, detail) = match row {
                PickerRow::Follow { name } => ("Follow desktop".to_string(), name.clone()),
                PickerRow::Theme(theme) => (theme.name.clone(), theme.mode.label().to_string()),
                PickerRow::Custom => ("Custom".to_string(), "built-in".to_string()),
            };
            let cursor = if idx == picker.selected { ">" } else { " " };
            let style = if idx == picker.selected {
                selected_style
            } else {
                idle
            };
            lines.push(settings_row(
                &format!("{cursor} {label:<name_w$} {detail}"),
                box_w,
                rule,
                style,
            ));
        }
        lines.push(settings_bottom(box_w, rule));
    }

    let pinned = wrap_lines(&actions, box_w.max(1));
    let pin_h = (pinned.len() as u16).min(content.height);
    let scroll_area = Rect {
        x: content.x,
        y: content.y,
        width: content.width,
        height: content.height.saturating_sub(pin_h),
    };
    paint_settings_lines(
        frame,
        app,
        scroll_area,
        lines,
        selected_line,
        hex_at,
        hex_cols,
    );
    if pin_h > 0 {
        let pin_area = Rect {
            x: content.x,
            y: content.y + scroll_area.height,
            width: content.width,
            height: pin_h,
        };
        let pin_lines: Vec<Line> = pinned
            .into_iter()
            .take(pin_h as usize)
            .map(|text| {
                Line::from(Span::styled(
                    text,
                    Style::default().fg(app.theme.text_secondary),
                ))
            })
            .collect();
        frame.render_widget(
            Paragraph::new(pin_lines).style(
                Style::default()
                    .fg(app.theme.text_secondary)
                    .bg(app.theme.modal_background),
            ),
            pin_area,
        );
    }
}

pub(crate) fn settings_sheet_width(body: u16) -> u16 {
    if body < 80 {
        body
    } else {
        (body / 2).max(1).min(body)
    }
}

fn render_settings_page(frame: &mut Frame, app: &mut App, content: Rect) {
    let rows = crate::settings::items(app.settings_nav);
    if !rows.is_empty() && app.settings_row >= rows.len() {
        app.settings_row = rows.len() - 1;
    }
    let selected_style = Style::default()
        .fg(app.theme.text_active_focus)
        .bg(app.theme.selected_background);
    let idle = Style::default().fg(app.theme.modal_text);
    let header = Style::default()
        .fg(app.theme.modal_header)
        .add_modifier(Modifier::BOLD);
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "Tab section   j/k move   Enter   Esc close",
        Style::default().fg(app.theme.text_secondary),
    )));
    let mut selected_line = None;
    for slot in crate::settings::slots(app.settings_nav) {
        match slot {
            crate::settings::Slot::Head(title) => {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(title, header)));
            }
            crate::settings::Slot::Row(index) => {
                let Some(row) = rows.get(index) else {
                    continue;
                };
                if index == app.settings_row {
                    selected_line = Some(lines.len());
                }
                let value = crate::settings::value(app, row.id);
                let on = index == app.settings_row;
                let text = pref_text(row.title, row.keys, &value, on);
                let style = if on { selected_style } else { idle };
                lines.push(Line::from(Span::styled(text, style)));
            }
        }
    }
    paint_settings_lines(frame, app, content, lines, selected_line, None, 0);
}

fn pref_text(title: &str, keys: &str, value: &str, on: bool) -> String {
    let marker = if on { ">" } else { " " };
    if value.is_empty() && keys.is_empty() {
        format!("{marker} {title}")
    } else if value.is_empty() {
        format!("{marker} {title}  {keys}")
    } else if keys.is_empty() {
        format!("{marker} {title}  {value}")
    } else {
        format!("{marker} {title}  {value}  {keys}")
    }
}

fn render_vault_picker(frame: &mut Frame, app: &App) {
    let Some(Modal::VaultPicker { selected }) = &app.modal else {
        return;
    };
    let selected = *selected;
    let empty = app.registry.vaults.is_empty();
    let title = if empty {
        " Create or open a vault ".to_string()
    } else {
        format!(
            " Open vault  {} ",
            list_count(selected, app.registry.vaults.len())
        )
    };
    let area = centered_rect(70, 50, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines: Vec<Line> = if empty {
        ["Create vault", "Open existing vault"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| picker_line(app, i == selected, label.to_string()))
            .collect()
    } else {
        let span = visible_span(app.registry.vaults.len(), selected, inner.height as usize);
        app.registry.vaults[span.clone()]
            .iter()
            .enumerate()
            .map(|(offset, entry)| {
                let i = span.start + offset;
                picker_line(
                    app,
                    i == selected,
                    format!("{}  {}", entry.name, entry.path),
                )
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn finder_hit_line(app: &App, on: bool, hit: &dd_vault_core::FileHit) -> Line<'static> {
    let marker = if on { ">" } else { " " };
    let style = if on {
        Style::default()
            .fg(app.theme.text_active_focus)
            .bg(app.theme.selected_background)
    } else {
        Style::default().fg(app.theme.modal_text)
    };
    let mut label = hit.title.clone();
    if hit.title != hit.path {
        label.push_str(&format!("  {}", hit.path));
    }
    let mut spans = vec![Span::styled(format!("{marker} {label}"), style)];
    if let Some(snippet) = &hit.snippet {
        let mark = style.fg(app.theme.info).add_modifier(Modifier::BOLD);
        spans.push(Span::styled("  ".to_string(), style));
        for (text, marked) in dd_vault_core::marked_parts(snippet) {
            if marked {
                spans.push(Span::styled(text, mark));
            } else {
                spans.push(Span::styled(text, style));
            }
        }
    }
    Line::from(spans)
}

fn picker_line(app: &App, on: bool, label: String) -> Line<'static> {
    let marker = if on { ">" } else { " " };
    let style = if on {
        Style::default()
            .fg(app.theme.text_active_focus)
            .bg(app.theme.selected_background)
    } else {
        Style::default().fg(app.theme.modal_text)
    };
    Line::from(Span::styled(format!("{marker} {label}"), style))
}

fn render_palette(frame: &mut Frame, app: &mut App) {
    let Some((query, cursor, selected, items)) = (match &app.modal {
        Some(Modal::Palette {
            query,
            cursor,
            selected,
            items,
        }) => Some((query.clone(), *cursor, *selected, items.clone())),
        _ => None,
    }) else {
        return;
    };
    let area = centered_rect(70, 70, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(format!(
            " Command palette  {} ",
            list_count(selected, items.len())
        ))
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);
    app.modal_line = TextLine {
        area: chunks[0],
        prefix: 2,
    };
    frame.render_widget(
        Paragraph::new(caret_line("> ", &query, cursor, false)).style(
            Style::default()
                .fg(app.theme.input_text_focus)
                .bg(app.theme.modal_background),
        ),
        chunks[0],
    );
    let lines: Vec<Line> = if items.is_empty() {
        vec![Line::from(Span::styled(
            "No matches",
            Style::default().fg(app.theme.text_secondary),
        ))]
    } else {
        let span = visible_span(items.len(), selected, chunks[1].height as usize);
        items[span.clone()]
            .iter()
            .enumerate()
            .map(|(offset, item)| {
                let i = span.start + offset;
                picker_line(
                    app,
                    i == selected,
                    format!("{:<28}  {}", item.label, item.keys),
                )
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines), chunks[1]);
}

fn render_finder(frame: &mut Frame, app: &mut App) {
    use crate::app::FinderKind;
    let Some((kind, query, cursor, selected, hits)) = (match &app.modal {
        Some(Modal::Finder {
            kind,
            query,
            cursor,
            selected,
            hits,
        }) => Some((*kind, query.clone(), *cursor, *selected, hits.clone())),
        _ => None,
    }) else {
        return;
    };
    let count = list_count(selected, hits.len());
    let title = match kind {
        FinderKind::Files => format!(" Files  {count} "),
        FinderKind::Content => format!(" Search  {count} "),
        FinderKind::Tags => format!(" Tags  {count} "),
        FinderKind::Wiki => format!(" Wikilink  {count} "),
        FinderKind::Backlinks => format!(" Backlinks  {count} "),
        FinderKind::Health => format!(" Link health  {count} "),
        FinderKind::LinkMap => format!(" Link map  {count} "),
    };
    let area = centered_rect(80, 70, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);
    app.modal_line = TextLine {
        area: chunks[0],
        prefix: 2,
    };
    frame.render_widget(
        Paragraph::new(caret_line("> ", &query, cursor, false)).style(
            Style::default()
                .fg(app.theme.input_text_focus)
                .bg(app.theme.modal_background),
        ),
        chunks[0],
    );
    let lines: Vec<Line> = if hits.is_empty() {
        vec![Line::from(Span::styled(
            app.finder_empty,
            Style::default().fg(app.theme.text_secondary),
        ))]
    } else {
        let span = visible_span(hits.len(), selected, chunks[1].height as usize);
        hits[span.clone()]
            .iter()
            .enumerate()
            .map(|(offset, hit)| {
                let i = span.start + offset;
                finder_hit_line(app, i == selected, hit)
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines), chunks[1]);
}

fn render_move(frame: &mut Frame, app: &mut App) {
    let Some((from, query, cursor, selected, folders)) = (match &app.modal {
        Some(Modal::MoveTo {
            from,
            query,
            cursor,
            selected,
            folders,
        }) => Some((
            from.clone(),
            query.clone(),
            *cursor,
            *selected,
            folders.clone(),
        )),
        _ => None,
    }) else {
        return;
    };
    let hits = dd_vault_core::filter_folders(&folders, &query);
    let file_name = from
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| from.display().to_string());
    let to = hits
        .get(selected)
        .map(|dest| {
            let folder = dd_vault_core::folder_label(dest);
            if folder == "/" {
                file_name.clone()
            } else {
                format!("{folder}{file_name}")
            }
        })
        .unwrap_or_else(|| "choose a folder".to_string());
    let count = list_count(selected, hits.len());
    let area = centered_rect(80, 70, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(format!(" Move {file_name}  {count} "))
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);
    app.modal_line = TextLine {
        area: chunks[0],
        prefix: 6,
    };
    frame.render_widget(
        Paragraph::new(caret_line("Find  ", &query, cursor, false)).style(
            Style::default()
                .fg(app.theme.input_text_focus)
                .bg(app.theme.modal_background),
        ),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(format!("To    {to}")))
            .style(Style::default().fg(app.theme.text_secondary)),
        chunks[1],
    );
    let lines: Vec<Line> = if hits.is_empty() {
        vec![Line::from(Span::styled(
            "No matching folders",
            Style::default().fg(app.theme.text_secondary),
        ))]
    } else {
        let span = visible_span(hits.len(), selected, chunks[2].height as usize);
        hits[span.clone()]
            .iter()
            .enumerate()
            .map(|(offset, dest)| {
                let index = span.start + offset;
                let mark = if index == selected { "› " } else { "  " };
                let label = format!("{mark}{}", dd_vault_core::folder_label(dest));
                let style = if index == selected {
                    Style::default()
                        .fg(app.theme.text_active_focus)
                        .bg(app.theme.selected_background)
                } else {
                    Style::default().fg(app.theme.modal_text)
                };
                if chunks[2].height > 0 {
                    app.move_rows.push((
                        Rect {
                            x: chunks[2].x,
                            y: chunks[2].y + offset as u16,
                            width: chunks[2].width,
                            height: 1,
                        },
                        index,
                    ));
                }
                Line::from(Span::styled(label, style))
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines), chunks[2]);
}

fn cached_preview_text(
    app: &mut App,
    pal: dd_render::PreviewPalette,
    max_w: u16,
    max_rows: u16,
    max_diagram_rows: u16,
) -> Text<'static> {
    let src = app.editor.text();
    let rel = app.editor.rel.clone();
    let epoch = app.preview_epoch;
    if let Some(c) = &app.preview_cache {
        if c.rel == rel
            && c.src == src
            && c.max_w == max_w
            && c.max_rows == max_rows
            && c.max_diagram_rows == max_diagram_rows
            && c.pal == pal
            && c.epoch == epoch
        {
            return c.text.clone();
        }
    }

    let vault_root = app.vault.as_ref().map(|v| v.root.clone());
    let note_rel = rel.as_ref().map(std::path::PathBuf::from);
    let tree = &app.tree;
    let resolve = |target: &str| -> Option<String> {
        let name = target.split('#').next()?.split('|').next()?.trim();
        if dd_render::looks_like_image(name) {
            return None;
        }
        let found = tree.find_file(name)?;
        let root = vault_root.as_ref()?;
        let raw = dd_vault_core::read_vault_text(root, &found, 2_000_000).ok()?;
        let mut lines: Vec<&str> = raw.lines().take(80).collect();
        if raw.lines().count() > 80 {
            lines.push("…");
        }
        Some(lines.join("\n"))
    };
    let resolve_image = |url: &str| -> Option<Vec<u8>> {
        let root = vault_root.as_ref()?;
        if let Some(path) = crate::images::resolve_image_path(root, note_rel.as_deref(), url) {
            return dd_vault_core::read_prefix_nofollow(&path, 32 * 1024 * 1024).ok();
        }
        let base = std::path::Path::new(url).file_name()?.to_string_lossy();
        let found = tree.find_file(base.as_ref())?;
        dd_vault_core::read_vault_bytes(root, &found, 32 * 1024 * 1024).ok()
    };
    let (text, links) = dd_render::render_markdown_annotated(
        &src,
        pal,
        Some(&resolve),
        Some(&resolve_image),
        max_w,
        max_rows,
        max_diagram_rows,
    );
    #[cfg(test)]
    {
        app.preview_builds = app.preview_builds.saturating_add(1);
    }
    app.preview_cache = Some(PreviewCache {
        rel,
        src,
        max_w,
        max_rows,
        max_diagram_rows,
        pal,
        epoch,
        text: text.clone(),
        links,
    });
    text
}

fn render_preview(frame: &mut Frame, app: &mut App, border: ratatui::style::Color) {
    use dd_render::PreviewPalette;

    let title = if app.preview_read {
        " reading "
    } else {
        " preview "
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border))
        .style(
            Style::default()
                .fg(app.theme.text_primary)
                .bg(app.theme.body_background),
        );
    let inner = block.inner(app.preview_area);
    frame.render_widget(block, app.preview_area);
    app.preview_inner = inner;
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if app.editor.rel.is_none() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "open a note to preview",
                Style::default().fg(app.theme.text_secondary),
            ))),
            inner,
        );
        return;
    }

    let pal = PreviewPalette {
        text: app.theme.text_primary,
        muted: app.theme.text_secondary,
        heading: app.theme.text_labels,
        focus: app.theme.text_active_focus,
        link: app.theme.links,
        code: app.theme.files,
        quote: app.theme.text_secondary,
        success: app.theme.success,
        warning: app.theme.warning,
        error: app.theme.error,
        info: app.theme.info,
        background: app.theme.body_background,
    };
    let max_w = inner.width.saturating_sub(1).max(1);
    let (max_rows, max_diagram_rows) = if app.preview_read {
        let h = inner.height.max(1);
        (h, h)
    } else {
        (
            inner.height.clamp(1, 16),
            inner.height.saturating_mul(2).clamp(16, 48),
        )
    };
    let text = cached_preview_text(app, pal, max_w, max_rows, max_diagram_rows);
    if app.preview_read {
        render_preview_reading(frame, app, inner, &text);
        return;
    }
    app.preview_lines.clear();
    let total = text.lines.len();
    let vis = inner.height as usize;
    let max_scroll = total.saturating_sub(vis);
    if app.preview_scroll as usize > max_scroll {
        app.preview_scroll = max_scroll as u16;
    }
    frame.render_widget(
        Paragraph::new(text)
            .style(
                Style::default()
                    .fg(app.theme.text_primary)
                    .bg(app.theme.body_background),
            )
            .wrap(Wrap { trim: false })
            .scroll((app.preview_scroll, 0)),
        inner,
    );
    if total > vis && vis > 0 {
        paint_scrollbar(
            frame,
            inner,
            app.preview_scroll as usize,
            total,
            app.theme.scrollbar,
            app.theme.scrollbar_hover,
            app.theme.body_background,
        );
    }
}

fn render_preview_reading(frame: &mut Frame, app: &mut App, inner: Rect, text: &Text<'_>) {
    let width = inner.width.saturating_sub(1).max(1) as usize;
    let rows = preview_display_lines(text, width);
    app.preview_origin = rows.iter().map(|(_, line, col)| (*line, *col)).collect();
    app.preview_lines = rows.into_iter().map(|(text, _, _)| text).collect();
    let n = app.preview_lines.len().max(1);
    if app.preview_row >= app.preview_lines.len() {
        app.preview_row = app.preview_lines.len().saturating_sub(1);
    }
    app.reveal_preview_cursor();
    let vis = inner.height as usize;
    let total = app.preview_lines.len();
    let max_scroll = total.saturating_sub(vis);
    if app.preview_scroll as usize > max_scroll {
        app.preview_scroll = max_scroll as u16;
    }
    let anchor = app.preview_visual;
    let cursor = app.preview_row.min(n - 1);
    let (sel_a, sel_b) = anchor
        .map(|a| {
            let a = a.min(n - 1);
            (a.min(cursor), a.max(cursor))
        })
        .unwrap_or((cursor, cursor));
    let sel_fg = app.theme.text_active_focus;
    let sel_bg = app.theme.selected_background;
    let cur_fg = app.theme.base_background;
    let cur_bg = app.theme.cursor;
    let text_fg = app.theme.text_primary;
    let styled: Vec<Line> = app
        .preview_lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let shown = if line.is_empty() {
                " ".to_string()
            } else {
                line.clone()
            };
            let style = if anchor.is_some() && i >= sel_a && i <= sel_b {
                Style::default().fg(sel_fg).bg(sel_bg)
            } else if i == cursor {
                Style::default().fg(cur_fg).bg(cur_bg)
            } else {
                Style::default().fg(text_fg)
            };
            Line::from(Span::styled(shown, style))
        })
        .collect();
    frame.render_widget(
        Paragraph::new(Text::from(styled))
            .style(
                Style::default()
                    .fg(app.theme.text_primary)
                    .bg(app.theme.body_background),
            )
            .scroll((app.preview_scroll, 0)),
        inner,
    );
    if total > vis && vis > 0 {
        paint_scrollbar(
            frame,
            inner,
            app.preview_scroll as usize,
            total,
            app.theme.scrollbar,
            app.theme.scrollbar_hover,
            app.theme.body_background,
        );
    }
}

fn preview_display_lines(text: &Text<'_>, width: usize) -> Vec<(String, usize, usize)> {
    let width = width.max(1);
    let mut out = Vec::new();
    for (line_i, line) in text.lines.iter().enumerate() {
        let plain: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let starts = dd_edit::wrap_row_starts(&plain, width);
        let chars: Vec<char> = plain.chars().collect();
        if chars.is_empty() {
            out.push((String::new(), line_i, 0));
            continue;
        }
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(chars.len());
            let row: String = chars[start..end].iter().collect();
            out.push((row, line_i, start));
        }
    }
    if out.is_empty() {
        out.push((String::new(), 0, 0));
    }
    out
}

fn render_editor(frame: &mut Frame, app: &mut App, editor_border: ratatui::style::Color) {
    use dd_edit::Mode;

    let block = Block::default()
        .title(app.editor_title_in(app.editor_area.width as usize))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(editor_border))
        .style(
            Style::default()
                .fg(app.theme.text_primary)
                .bg(app.theme.body_background),
        );
    let inner = block.inner(app.editor_area);
    frame.render_widget(block, app.editor_area);
    app.editor_inner = inner;
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cmd = matches!(app.editor.mode, Mode::Command | Mode::Search);
    let text_h = if cmd {
        inner.height.saturating_sub(1)
    } else {
        inner.height
    };
    let wrap_w = app.editor_wrap_width();
    if app.editor.follow_caret {
        app.editor.ensure_scroll_wrapped(text_h as usize, wrap_w);
    } else {
        app.editor.clamp_scroll_wrapped(text_h as usize, wrap_w);
    }
    if wrap_w == usize::MAX {
        let clip = (inner
            .width
            .saturating_sub(app.editor.gutter_cols())
            .saturating_sub(1) as usize)
            .max(1);
        app.editor.ensure_scroll_x(clip);
    } else {
        app.editor.scroll_x = 0;
    }

    let blank = app.editor.rel.is_none()
        && !app.editor.dirty
        && app.editor.text().is_empty()
        && matches!(app.editor.mode, Mode::Normal);
    if blank {
        let hints: &[&str] = if app.vault.is_some() {
            &["n: New note", "t: Today's note"]
        } else {
            &["c: Create vault", "o: Open existing vault"]
        };
        let hint_style = Style::default().fg(app.theme.text_secondary);
        let lines: Vec<Line> = hints
            .iter()
            .map(|text| Line::from(Span::styled(*text, hint_style)))
            .collect();
        frame.render_widget(
            Paragraph::new(lines).style(
                Style::default()
                    .fg(app.theme.text_primary)
                    .bg(app.theme.body_background),
            ),
            inner,
        );
        return;
    }

    let lines = editor_visual_lines(app, text_h as usize);
    let text_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: text_h,
    };
    frame.render_widget(
        Paragraph::new(lines).style(
            Style::default()
                .fg(app.theme.text_primary)
                .bg(app.theme.body_background),
        ),
        text_area,
    );

    let total = app.editor.visual_len(wrap_w);
    let vis = text_h as usize;
    if total > vis && vis > 0 {
        paint_scrollbar(
            frame,
            text_area,
            app.editor.visual_origin(wrap_w),
            total,
            app.theme.scrollbar,
            app.theme.scrollbar_hover,
            app.theme.body_background,
        );
    }

    if cmd {
        let prefix = if app.editor.mode == Mode::Search {
            "/"
        } else {
            ":"
        };
        let cmd_area = Rect {
            x: inner.x,
            y: inner.y + text_h,
            width: inner.width,
            height: 1,
        };
        app.cmd_line = TextLine {
            area: cmd_area,
            prefix: 1,
        };
        frame.render_widget(
            Paragraph::new(caret_line(
                prefix,
                &app.editor.cmdline,
                app.editor.cmdline_cursor,
                false,
            ))
            .style(
                Style::default()
                    .fg(app.theme.input_text_focus)
                    .bg(app.theme.modal_background),
            ),
            cmd_area,
        );
    }
}

fn editor_visual_lines(app: &App, text_h: usize) -> Vec<Line<'static>> {
    use crate::highlight::highlight_line;
    use dd_edit::Mode;

    let (cur_line, cur_col) = app.editor.cursor_line_col();
    let visual = app.editor.visual_highlight();
    let lines_n = app.editor.line_count();
    let gutter_w = app.editor.gutter_cols().saturating_sub(1) as usize;
    let wrap_w = app.editor_wrap_width();
    let insert = app.editor.mode == Mode::Insert;
    let gutter_style = Style::default().fg(app.theme.text_secondary);
    let cur_line_text = if cur_line < lines_n {
        app.editor.line(cur_line)
    } else {
        String::new()
    };
    let (cur_row, local_col) = dd_edit::visual_cursor(&cur_line_text, cur_col, wrap_w);

    let mut lines = Vec::new();
    let mut buf_idx = app.editor.scroll;
    let mut skip = app.editor.scroll_off;
    while lines.len() < text_h && buf_idx < lines_n {
        let raw = app.editor.line(buf_idx);
        let mut content = highlight_line(&raw, &app.theme);
        if let Some((a, b)) = visual {
            let start = line_char_start(&app.editor, buf_idx);
            content = apply_selection(content, start, a, b, &app.theme);
        }
        let mut chunks = split_spans(&content, wrap_w);
        let mut col_shift = 0usize;
        if wrap_w == usize::MAX {
            let clip = (app
                .editor_inner
                .width
                .saturating_sub(app.editor.gutter_cols())
                .saturating_sub(1) as usize)
                .max(1);
            let source = chunks.first().map(Vec::as_slice).unwrap_or(&[]);
            let (windowed, skipped) = window_spans(source, app.editor.scroll_x, clip);
            chunks = vec![windowed];
            col_shift = skipped;
        }
        let extra = buf_idx == cur_line && cur_row >= chunks.len();
        let total_rows = chunks.len() + usize::from(extra);
        let mut row_i = skip.min(total_rows);
        while row_i < total_rows && lines.len() < text_h {
            let mut spans = vec![gutter_span(row_i == 0, buf_idx + 1, gutter_w, gutter_style)];
            let chunk = if row_i < chunks.len() {
                chunks[row_i].clone()
            } else {
                Vec::new()
            };
            let chunk_chars = chunk.iter().map(|span| span.content.chars().count()).sum();
            let local = local_col.saturating_sub(col_shift);
            let show_caret = buf_idx == cur_line
                && row_i == cur_row
                && local_col >= col_shift
                && local <= chunk_chars;
            if show_caret {
                spans.extend(with_cursor(Line::from(chunk), local, &app.theme, insert));
            } else {
                spans.extend(chunk);
            }
            lines.push(Line::from(spans));
            row_i += 1;
        }
        skip = 0;
        buf_idx += 1;
    }
    lines
}

fn gutter_span(show_num: bool, line_no: usize, gutter_w: usize, style: Style) -> Span<'static> {
    let text = if show_num {
        format!("{:>gutter_w$} ", line_no)
    } else {
        " ".repeat(gutter_w + 1)
    };
    Span::styled(text, style)
}

/// Keep the display window of a highlighted row. `skipped` is chars left of the window.
fn window_spans(spans: &[Span<'_>], scroll_x: usize, cols: usize) -> (Vec<Span<'static>>, usize) {
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
    let (visible, skipped) = dd_edit::display_window(&text, scroll_x, cols);
    let take = visible.chars().count();
    let end = skipped + take;
    let mut out = Vec::new();
    let mut pos = 0usize;
    for span in spans {
        let chars: Vec<char> = span.content.chars().collect();
        let span_end = pos + chars.len();
        let from = skipped.max(pos);
        let to = end.min(span_end);
        if from < to {
            let chunk: String = chars[from - pos..to - pos].iter().collect();
            out.push(Span::styled(chunk, span.style));
        }
        pos = span_end;
    }
    (out, skipped)
}

/// Break a highlighted line on the same word boundaries as the editor wrap.
fn split_spans(line: &Line<'_>, width: usize) -> Vec<Vec<Span<'static>>> {
    let width = if width == 0 { 1 } else { width };
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    let mut bounds = dd_edit::wrap_row_starts(&text, width);
    let len = text.chars().count();
    if bounds.last().copied() != Some(len) {
        bounds.push(len);
    }
    if bounds.len() < 2 {
        bounds = vec![0, len];
    }
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new(); bounds.len() - 1];
    let mut pos = 0usize;
    for span in &line.spans {
        let chars: Vec<char> = span.content.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            let row = bounds.partition_point(|&b| b <= pos).saturating_sub(1);
            let row = row.min(rows.len().saturating_sub(1));
            let row_end = bounds.get(row + 1).copied().unwrap_or(len).max(pos + 1);
            let take = (row_end - pos).min(chars.len() - i);
            let chunk: String = chars[i..i + take].iter().collect();
            rows[row].push(Span::styled(chunk, span.style));
            pos += take;
            i += take;
        }
    }
    if rows.is_empty() {
        rows.push(Vec::new());
    }
    rows
}

fn apply_selection(
    line: Line<'_>,
    line_start: usize,
    a: usize,
    b: usize,
    theme: &crate::theme::AppTheme,
) -> Line<'static> {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    if text.is_empty() {
        if a <= line_start && b > line_start {
            return Line::from(Span::styled(
                " ",
                Style::default()
                    .fg(theme.text_active_focus)
                    .bg(theme.selected_background),
            ));
        }
        return Line::from(text);
    }
    let sel = Style::default()
        .fg(theme.text_active_focus)
        .bg(theme.selected_background);
    let mut spans = Vec::new();
    let mut col = 0usize;
    for span in line.spans {
        let s = span.content.as_ref();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            let abs = line_start + col + i;
            let selected = abs >= a && abs < b;
            let mut j = i + 1;
            while j < chars.len() {
                let absj = line_start + col + j;
                if (absj >= a && absj < b) != selected {
                    break;
                }
                j += 1;
            }
            let chunk: String = chars[i..j].iter().collect();
            if selected {
                spans.push(Span::styled(chunk, sel));
            } else {
                spans.push(Span::styled(chunk, span.style));
            }
            i = j;
        }
        col += chars.len();
    }
    Line::from(spans)
}

fn line_char_start(editor: &dd_edit::Editor, line: usize) -> usize {
    // Approximate: sum lengths of previous lines + newlines.
    let mut n = 0usize;
    for i in 0..line {
        n += editor.line(i).chars().count() + 1;
    }
    n
}

fn with_cursor(
    line: Line<'_>,
    col: usize,
    theme: &crate::theme::AppTheme,
    insert: bool,
) -> Vec<Span<'static>> {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    let chars: Vec<char> = text.chars().collect();
    let bar = Span::styled(
        "▏",
        Style::default()
            .fg(theme.cursor)
            .add_modifier(Modifier::SLOW_BLINK),
    );
    let mut out = Vec::new();
    if chars.is_empty() {
        if insert {
            out.push(bar);
        } else {
            out.push(Span::styled(
                " ",
                Style::default().fg(theme.base_background).bg(theme.cursor),
            ));
        }
        return out;
    }
    let mut i = 0usize;
    let mut placed = false;
    for span in line.spans {
        let s = span.content.as_ref();
        let n = s.chars().count();
        if col < i || col >= i + n {
            out.push(Span::styled(s.to_string(), span.style));
        } else {
            let rel = col - i;
            let pre: String = s.chars().take(rel).collect();
            let ch = s.chars().nth(rel).unwrap_or(' ');
            let post: String = s.chars().skip(rel + 1).collect();
            if !pre.is_empty() {
                out.push(Span::styled(pre, span.style));
            }
            if insert {
                out.push(bar.clone());
                out.push(Span::styled(ch.to_string(), span.style));
            } else {
                out.push(Span::styled(
                    ch.to_string(),
                    span.style.bg(theme.cursor).fg(theme.base_background),
                ));
            }
            placed = true;
            if !post.is_empty() {
                out.push(Span::styled(post, span.style));
            }
        }
        i += n;
    }
    if col >= chars.len() || (insert && !placed) {
        if insert {
            out.push(bar);
        } else {
            out.push(Span::styled(
                " ",
                Style::default().fg(theme.base_background).bg(theme.cursor),
            ));
        }
    }
    out
}

fn empty_vault_hint(inner_width: u16) -> Vec<&'static str> {
    if inner_width >= 15 {
        vec!["c: Create vault", "o: Open vault"]
    } else {
        vec!["c create", "o open"]
    }
}

fn tree_label_cols(inner_w: u16, inner_h: u16, rows: usize) -> usize {
    let scroll = if inner_h > 0 && rows > inner_h as usize {
        1
    } else {
        0
    };
    inner_w.saturating_sub(scroll) as usize
}

fn row_body(row: &VisibleRow) -> String {
    if row.hint.is_empty() {
        row.name.clone()
    } else {
        format!("{}  {}", row.name, row.hint)
    }
}

fn tree_title(
    app: &App,
    count: usize,
    rows: &[VisibleRow],
    label_cols: usize,
    width: usize,
) -> String {
    let Some(vault) = app.vault.as_ref() else {
        return tree_title_text("vault", "", None, None, width);
    };
    let clipped = rows.get(app.tree.selected).and_then(|row| {
        let room = label_cols.saturating_sub(row.prefix.chars().count());
        if row_body(row).chars().count() > room {
            let shown = row.rel.display().to_string();
            if shown.is_empty() {
                None
            } else {
                Some(shown)
            }
        } else {
            None
        }
    });
    tree_title_text(
        &vault.name,
        &app.tree.filter,
        clipped.as_deref(),
        Some(count),
        width,
    )
}

fn render_tree_rows(
    frame: &mut Frame,
    app: &App,
    inner: Rect,
    rows: &[VisibleRow],
    label_cols: usize,
) {
    if rows.is_empty() && !app.tree.filter.is_empty() {
        frame.render_widget(
            Paragraph::new(dd_vault_core::FILTER_EMPTY).style(
                Style::default()
                    .fg(app.theme.text_secondary)
                    .bg(app.theme.body_background),
            ),
            inner,
        );
        return;
    }
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let room = label_cols.saturating_sub(row.prefix.chars().count()).max(1);
            let name = middle_ellipsis(&row_body(row), room);
            let selected = i == app.tree.selected && app.pane == Pane::Tree;
            if selected {
                Line::from(Span::styled(
                    format!("{}{name}", row.prefix),
                    Style::default()
                        .fg(app.theme.text_active_focus)
                        .bg(app.theme.selected_background),
                ))
            } else {
                let color = match row.kind {
                    NodeKind::Dir => app.theme.folders,
                    NodeKind::File => app.theme.files,
                    NodeKind::Symlink => app.theme.links,
                };
                let prefix_color = if row.marker.is_some() {
                    app.theme.info
                } else {
                    app.theme.text_secondary
                };
                Line::from(vec![
                    Span::styled(row.prefix.clone(), Style::default().fg(prefix_color)),
                    Span::styled(name, Style::default().fg(color)),
                ])
            }
        })
        .collect();
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                Style::default()
                    .fg(app.theme.text_primary)
                    .bg(app.theme.body_background),
            )
            .scroll((app.tree.scroll as u16, 0)),
        inner,
    );
}

fn render_prompt(frame: &mut Frame, app: &mut App) {
    let Some((kind, draft, cursor, mask)) = (match &app.modal {
        Some(Modal::Prompt {
            kind,
            draft,
            cursor,
        }) => Some((
            kind.clone(),
            draft.clone(),
            *cursor,
            matches!(kind, PromptKind::AiKey { .. }),
        )),
        _ => None,
    }) else {
        return;
    };
    let title = match &kind {
        PromptKind::New { parent } => {
            let loc = if parent.as_os_str().is_empty() {
                "/".to_string()
            } else {
                parent.display().to_string()
            };
            format!(" New in {loc}  (name/ = folder) ")
        }
        PromptKind::Rename { rel } => format!(" Rename {} ", rel.display()),
        PromptKind::GitCommit { then_push: false } => " Git commit message ".to_string(),
        PromptKind::GitCommit { then_push: true } => " Commit all changes, then push ".to_string(),
        PromptKind::AiProvider => format!(" AI provider ({}) ", dd_ai::provider_ids_hint()),
        PromptKind::AiKey { .. } => {
            format!(" API key for {} ", app.ai.settings.provider)
        }
        PromptKind::AiModel => " AI model ".to_string(),
        PromptKind::VaultPath { create: true } => " Create a vault ".to_string(),
        PromptKind::VaultPath { create: false } => " Open a vault ".to_string(),
        PromptKind::SaveAs => " Save as notes/ ".to_string(),
        PromptKind::NewNote => " New note in notes/ ".to_string(),
        PromptKind::MoveRename { .. } => " New file name ".to_string(),
    };
    let area = centered_rect(70, 30, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(app.theme.input_border_focus))
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let hint = match &kind {
        PromptKind::AiProvider => {
            "openrouter · ollama (local) · spacexai   Enter confirm   Esc cancel"
        }
        PromptKind::AiKey { .. } => {
            "stored in ~/.config/ldnddev/ai.keys (mode 0600)   Enter confirm   Esc cancel"
        }
        PromptKind::AiModel => match app.ai.settings.provider.as_str() {
            "openrouter" => "e.g. openrouter/auto   Enter confirm   Esc cancel",
            "ollama" => "e.g. llama3.2   Enter confirm   Esc cancel",
            _ => "Enter confirm   Esc cancel",
        },
        _ => "Enter confirm   Esc cancel",
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);
    app.modal_line = TextLine {
        area: chunks[0],
        prefix: 0,
    };
    frame.render_widget(
        Paragraph::new(caret_line("", &draft, cursor, mask)).style(
            Style::default()
                .fg(app.theme.input_text_focus)
                .bg(app.theme.modal_background),
        ),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(app.theme.text_secondary)),
        chunks[1],
    );
}

fn caret_spans(text: &str, cursor: usize, mask: bool) -> Vec<Span<'static>> {
    let (before, cell, after) = dd_edit::line_parts(text, cursor, mask);
    vec![
        Span::raw(before),
        Span::styled(cell, Style::default().add_modifier(Modifier::REVERSED)),
        Span::raw(after),
    ]
}

fn caret_line(prefix: &str, text: &str, cursor: usize, mask: bool) -> Line<'static> {
    let mut spans = Vec::new();
    if !prefix.is_empty() {
        spans.push(Span::raw(prefix.to_string()));
    }
    spans.extend(caret_spans(text, cursor, mask));
    Line::from(spans)
}

fn render_notice(frame: &mut Frame, app: &App) {
    let Some(Modal::Notice { title, message }) = &app.modal else {
        return;
    };
    let area = centered_rect(70, 40, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title.clone())
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line> = message.lines().map(|l| Line::from(l.to_string())).collect();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter / Esc close",
        Style::default().fg(app.theme.text_secondary),
    )));
    let body = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(body, inner);
}

fn confirm_hint(app: &App) -> &'static str {
    match &app.modal {
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::Leave { .. },
            ..
        }) => "s save and continue    d discard    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::DiskConflict { .. },
            ..
        }) => "c compare    s save a copy    r reload    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::AiReview,
            ..
        }) => "o open original    c copy    Esc dismiss",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::Delete { .. },
            ..
        }) => "t move to trash    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::SaveFailed { .. },
            ..
        }) => "r retry    s save a copy    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::MoveReady { .. },
            ..
        }) => "y move and update    r review    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::MoveReview { .. },
            ..
        }) => "y move and update    Esc back    n cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::MoveCollision { .. },
            ..
        }) => "r rename and move    f another folder    Esc cancel",
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::MoveBlocked { .. },
            ..
        }) => "r retry    Esc cancel",
        _ => "y confirm    n / Esc cancel",
    }
}

fn render_confirm(frame: &mut Frame, app: &mut App) {
    let Some(message) = app.modal.as_ref().and_then(|modal| match modal {
        Modal::Confirm { message, .. } => Some(message.clone()),
        _ => None,
    }) else {
        return;
    };
    let anchor = format!("{:?}:{}", confirm_kind_anchor(&app.modal), message.len());
    if app.modal_anchor != anchor {
        app.modal_anchor = anchor;
        app.modal_scroll = 0;
    }
    let tall = matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: crate::app::ConfirmKind::AiSend,
            ..
        })
    );
    let screen = frame.area();
    let inner_w = screen
        .width
        .saturating_sub(8)
        .clamp(24, if tall { 78 } else { 68 });
    let wrap_at = inner_w as usize;
    let wrapped = wrap_lines(&message, wrap_at.max(1));
    let max_h = screen.height.saturating_sub(2).max(5);
    let want = (wrapped.len() as u16).saturating_add(3);
    let height = want.clamp(5, max_h);
    let width = (inner_w + 2).min(screen.width.max(1));
    let area = Rect {
        x: screen.x + screen.width.saturating_sub(width) / 2,
        y: screen.y + screen.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Confirm ")
        .borders(Borders::ALL)
        .border_style(app.theme.active_border)
        .title_style(
            Style::default()
                .fg(app.theme.modal_header)
                .add_modifier(Modifier::BOLD),
        )
        .style(
            Style::default()
                .bg(app.theme.modal_background)
                .fg(app.theme.modal_text),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }
    let hint = confirm_hint(app);
    let hint_row = Rect {
        x: inner.x,
        y: inner.y + inner.height.saturating_sub(1),
        width: inner.width,
        height: 1,
    };
    let body_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: inner.height.saturating_sub(1),
    };
    let max_scroll = wrapped.len().saturating_sub(body_area.height as usize);
    let start = (app.modal_scroll as usize).min(max_scroll);
    let visible: Vec<Line> = wrapped
        .iter()
        .skip(start)
        .take(body_area.height as usize)
        .map(|line| Line::from(line.clone()))
        .collect();
    frame.render_widget(Paragraph::new(visible), body_area);
    frame.render_widget(
        Paragraph::new(Span::styled(
            hint,
            Style::default().fg(app.theme.text_secondary),
        )),
        hint_row,
    );
}

fn confirm_kind_anchor(modal: &Option<Modal>) -> usize {
    match modal {
        Some(Modal::Confirm { kind, .. }) => match kind {
            crate::app::ConfirmKind::Delete { .. } => 1,
            crate::app::ConfirmKind::Discard { .. } => 2,
            crate::app::ConfirmKind::ReloadDisk { .. } => 3,
            crate::app::ConfirmKind::AiSend => 4,
            crate::app::ConfirmKind::ForgetVault { .. } => 5,
            crate::app::ConfirmKind::CreateNote { .. } => 6,
            crate::app::ConfirmKind::Leave { .. } => 7,
            crate::app::ConfirmKind::DiskConflict { .. } => 8,
            crate::app::ConfirmKind::AiReview => 9,
            crate::app::ConfirmKind::SaveFailed { .. } => 10,
            crate::app::ConfirmKind::MakeVault { .. } => 11,
            crate::app::ConfirmKind::PlaceNote { .. } => 12,
            crate::app::ConfirmKind::MoveReady { .. } => 13,
            crate::app::ConfirmKind::MoveReview { .. } => 14,
            crate::app::ConfirmKind::MoveCollision { .. } => 15,
            crate::app::ConfirmKind::MoveBlocked { .. } => 16,
        },
        _ => 0,
    }
}

fn visible_span(len: usize, selected: usize, rows: usize) -> std::ops::Range<usize> {
    if len == 0 || rows == 0 {
        return 0..0;
    }
    let selected = selected.min(len - 1);
    let rows = rows.min(len);
    let mut start = selected.saturating_sub(rows / 2);
    if start + rows > len {
        start = len - rows;
    }
    start..start + rows
}

fn list_count(selected: usize, len: usize) -> String {
    if len == 0 {
        "no matches".to_string()
    } else {
        let selected = selected.min(len - 1);
        format!("{} of {len}", selected + 1)
    }
}

fn wrap_lines(message: &str, width: usize) -> Vec<String> {
    let mut wrapped = Vec::new();
    for line in message.lines() {
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            wrapped.push(String::new());
            continue;
        }
        let mut index = 0;
        while index < chars.len() {
            let end = (index + width).min(chars.len());
            wrapped.push(chars[index..end].iter().collect());
            index = end;
        }
    }
    if wrapped.is_empty() {
        wrapped.push(String::new());
    }
    wrapped
}

fn paint_scrollbar(
    frame: &mut Frame,
    inner: Rect,
    scroll: usize,
    total: usize,
    scrollbar: ratatui::style::Color,
    hover: ratatui::style::Color,
    bg: ratatui::style::Color,
) {
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let track_x = inner.x + inner.width.saturating_sub(1);
    for row in 0..inner.height {
        frame.render_widget(
            Paragraph::new("│").style(Style::default().fg(scrollbar).bg(bg)),
            Rect {
                x: track_x,
                y: inner.y + row,
                width: 1,
                height: 1,
            },
        );
    }
    let total_h = inner.height as usize;
    let thumb_h = ((total_h * total_h) / total.max(1)).max(1).min(total_h);
    let scroll_range = total.saturating_sub(total_h).max(1);
    let thumb_top = (scroll * total_h.saturating_sub(thumb_h)) / scroll_range;
    for i in 0..thumb_h {
        let y = inner.y + (thumb_top + i) as u16;
        if y >= inner.y + inner.height {
            break;
        }
        frame.render_widget(
            Paragraph::new("█").style(Style::default().fg(hover).bg(bg)),
            Rect {
                x: track_x,
                y,
                width: 1,
                height: 1,
            },
        );
    }
}

pub fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn render_local_graph(frame: &mut Frame, app: &mut App) {
    let Some(Modal::LocalGraph { graph, selected }) = &app.modal else {
        return;
    };
    let area = frame.area();
    let paths = graph.cycle_paths();
    let selected_path = paths.get(*selected).map(String::as_str);
    let lines = crate::local_graph::render_lines(graph, selected_path, area.width, area.height);
    frame.render_widget(Clear, area);
    let text = lines.join("\n");
    let paragraph = Paragraph::new(text).style(
        Style::default()
            .bg(app.theme.modal_background)
            .fg(app.theme.modal_text),
    );
    frame.render_widget(paragraph, area);
}
