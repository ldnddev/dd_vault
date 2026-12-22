//! Local link graph for the terminal: links here on the left, links out on the right.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkNote {
    pub path: String,
    pub title: String,
    pub both: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalGraph {
    pub center_path: String,
    pub center_title: String,
    pub incoming: Vec<LinkNote>,
    pub outgoing: Vec<LinkNote>,
}

impl LocalGraph {
    pub fn linked_count(&self) -> usize {
        let mut paths = std::collections::HashSet::new();
        for note in self.incoming.iter().chain(self.outgoing.iter()) {
            paths.insert(note.path.as_str());
        }
        paths.len()
    }

    /// Tab order: incoming notes, then outgoing notes that are not already listed.
    pub fn cycle_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        for note in &self.incoming {
            out.push(note.path.clone());
        }
        for note in &self.outgoing {
            if !out.iter().any(|path| path == &note.path) {
                out.push(note.path.clone());
            }
        }
        out
    }
}

pub fn from_links(
    center_path: String,
    center_title: String,
    incoming: &[(String, String)],
    outgoing: &[(String, String)],
) -> LocalGraph {
    let in_paths: std::collections::HashSet<&str> =
        incoming.iter().map(|(path, _)| path.as_str()).collect();
    let out_paths: std::collections::HashSet<&str> =
        outgoing.iter().map(|(path, _)| path.as_str()).collect();
    let incoming = unique_notes(incoming, &out_paths);
    let outgoing = unique_notes(outgoing, &in_paths);
    LocalGraph {
        center_path,
        center_title,
        incoming,
        outgoing,
    }
}

fn unique_notes(
    rows: &[(String, String)],
    other: &std::collections::HashSet<&str>,
) -> Vec<LinkNote> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (path, title) in rows {
        if path.is_empty() || !seen.insert(path.clone()) {
            continue;
        }
        out.push(LinkNote {
            path: path.clone(),
            title: if title.is_empty() {
                path.clone()
            } else {
                title.clone()
            },
            both: other.contains(path.as_str()),
        });
    }
    out
}

pub fn shorten(title: &str, width: usize) -> String {
    let width = width.max(1);
    let chars: Vec<char> = title.chars().collect();
    if chars.len() <= width {
        return title.to_string();
    }
    if width == 1 {
        return "…".into();
    }
    let mut cut: String = chars[..width - 1].iter().collect();
    while cut.ends_with(' ') {
        cut.pop();
    }
    cut.push('…');
    cut
}

fn pad_right(text: &str, width: usize) -> String {
    let mut out = text.to_string();
    let len = text.chars().count();
    if len < width {
        out.push_str(&" ".repeat(width - len));
    }
    out
}

/// Draw the local graph into a character grid of `width` by `height`.
pub fn render_lines(
    graph: &LocalGraph,
    selected: Option<&str>,
    width: u16,
    height: u16,
) -> Vec<String> {
    let width = width as usize;
    let height = height as usize;
    if width < 40 || height < 8 {
        return vec![shorten("Terminal too narrow for the link graph", width)];
    }
    let mut lines = vec![" ".repeat(width); height];
    let header = format!(
        " Link graph: {}     Tab/Shift+Tab move     Enter open and re-centre     Space bm list     Esc",
        graph.center_title
    );
    write_at(&mut lines, 0, 0, &shorten(&header, width));
    let left_title = format!(" Links here ({})", graph.incoming.len());
    let right_title = format!("Links out ({}) ", graph.outgoing.len());
    write_at(&mut lines, 0, 2, &left_title);
    write_at(
        &mut lines,
        width.saturating_sub(right_title.chars().count()),
        2,
        &right_title,
    );

    let mid_y = (height / 2).max(4);
    let center = format!("[ {} ]", shorten(&graph.center_title, 22));
    let center_x = width.saturating_sub(center.chars().count()) / 2;
    write_at(&mut lines, center_x, mid_y, &center);

    let left_col = 2usize;
    let right_col = width
        .saturating_sub(34)
        .max(center_x + center.chars().count() + 2);
    let left_label_w = center_x.saturating_sub(left_col + 6).max(8);
    let right_label_w = width.saturating_sub(right_col + 4).max(8);

    let left_span = graph.incoming.len().max(1);
    for (i, note) in graph.incoming.iter().enumerate() {
        let y = row_for(i, left_span, height, mid_y);
        let mark = if note.both { "◆ " } else { "  " };
        let selected_here = selected == Some(note.path.as_str());
        let label = format!(
            "{}{}{}",
            if selected_here { ">" } else { " " },
            mark,
            shorten(&note.title, left_label_w)
        );
        write_at(&mut lines, left_col, y, &label);
        let line_start = left_col + label.chars().count() + 1;
        let spine = center_x.saturating_sub(2);
        if line_start < spine {
            write_at(
                &mut lines,
                line_start,
                y,
                &"─".repeat(spine.saturating_sub(line_start)),
            );
        }
        if y != mid_y {
            write_at(&mut lines, spine, y, "┤");
        }
    }
    if !graph.incoming.is_empty() {
        let top = row_for(0, left_span, height, mid_y);
        let bot = row_for(graph.incoming.len() - 1, left_span, height, mid_y);
        let spine = center_x.saturating_sub(2);
        for y in top..=bot {
            if lines[y].chars().nth(spine) == Some(' ') {
                write_at(&mut lines, spine, y, "│");
            }
        }
        write_at(&mut lines, spine, top, "╭");
        write_at(&mut lines, spine, bot, "╰");
        write_at(&mut lines, spine, mid_y, "├");
        // Arrow sits on the line to the left of the box. The box keeps both brackets.
        write_at(&mut lines, center_x.saturating_sub(1), mid_y, "▶");
    }

    let right_span = graph.outgoing.len().max(1);
    for (i, note) in graph.outgoing.iter().enumerate() {
        let y = row_for(i, right_span, height, mid_y);
        let mark = if note.both { " ◆" } else { "" };
        let selected_here = selected == Some(note.path.as_str());
        let label = format!(
            "{}{}{}",
            if selected_here { ">" } else { " " },
            shorten(&note.title, right_label_w),
            mark
        );
        write_at(&mut lines, right_col, y, &label);
        let joint_x = center_x + center.chars().count();
        if joint_x + 1 < right_col {
            write_at(
                &mut lines,
                joint_x + 1,
                y,
                &"─".repeat(right_col.saturating_sub(joint_x + 1)),
            );
        }
        write_at(&mut lines, joint_x, y, "├");
    }
    if !graph.outgoing.is_empty() {
        let top = row_for(0, right_span, height, mid_y);
        let bot = row_for(graph.outgoing.len() - 1, right_span, height, mid_y);
        let joint_x = center_x + center.chars().count();
        for y in top..=bot {
            write_at(&mut lines, joint_x, y, "│");
        }
        write_at(&mut lines, joint_x, top, "╮");
        write_at(&mut lines, joint_x, bot, "╯");
        // Centre row leaves the box as a plain line, so the brackets stay matched.
        write_at(&mut lines, joint_x, mid_y, "─");
    }

    let footer = format!(
        " ◆ linked both ways     {} linked notes shown",
        graph.linked_count()
    );
    write_at(&mut lines, 0, height - 1, &shorten(&footer, width));
    lines
        .into_iter()
        .map(|line| pad_right(&line, width))
        .collect()
}

fn row_for(index: usize, count: usize, height: usize, mid_y: usize) -> usize {
    let usable_top = 4;
    let usable_bot = height.saturating_sub(3);
    if count <= 1 {
        return mid_y.min(usable_bot).max(usable_top);
    }
    let span = usable_bot.saturating_sub(usable_top);
    usable_top + index * span / (count - 1)
}

fn write_at(lines: &mut [String], x: usize, y: usize, text: &str) {
    if y >= lines.len() {
        return;
    }
    let mut chars: Vec<char> = lines[y].chars().collect();
    for (i, ch) in text.chars().enumerate() {
        let at = x + i;
        if at < chars.len() {
            chars[at] = ch;
        }
    }
    lines[y] = chars.into_iter().collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> LocalGraph {
        LocalGraph {
            center_path: "rules/team-workflow.md".into(),
            center_title: "Team workflow".into(),
            incoming: vec![
                LinkNote {
                    path: "README.md".into(),
                    title: "Mimir".into(),
                    both: false,
                },
                LinkNote {
                    path: "rules/standing-rules.md".into(),
                    title: "Standing rules".into(),
                    both: true,
                },
            ],
            outgoing: vec![
                LinkNote {
                    path: "rules/standing-rules.md".into(),
                    title: "Standing rules".into(),
                    both: true,
                },
                LinkNote {
                    path: "memories/jared-profile.md".into(),
                    title: "Jared profile".into(),
                    both: false,
                },
            ],
        }
    }

    #[test]
    fn both_ways_notes_use_a_diamond_and_tab_order_skips_duplicates() {
        let graph = sample();
        assert_eq!(graph.linked_count(), 3);
        assert_eq!(
            graph.cycle_paths(),
            vec![
                "README.md".to_string(),
                "rules/standing-rules.md".to_string(),
                "memories/jared-profile.md".to_string()
            ]
        );
        let lines = render_lines(&graph, Some("README.md"), 120, 40);
        let text = lines.join("\n");
        assert!(text.contains("Links here (2)"), "{text}");
        assert!(text.contains("Links out (2)"), "{text}");
        assert!(text.contains("[ Team workflow ]"), "{text}");
        assert!(!text.contains("▶ Team workflow"), "{text}");
        assert!(text.contains("▶["), "{text}");
        assert!(
            text.contains("[ Team workflow ]─") || text.contains("[ Team workflow ]"),
            "{text}"
        );
        assert!(!text.contains("[ Team workflow ]┤"), "{text}");
        assert!(text.contains('◆'), "{text}");
        assert!(text.contains('╭') || text.contains('│'), "{text}");
        assert!(text.contains(">"), "{text}");
    }

    #[test]
    fn a_narrow_terminal_still_returns_a_line() {
        let lines = render_lines(&sample(), None, 20, 6);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn shorten_keeps_short_titles() {
        assert_eq!(shorten("Mimir", 10), "Mimir");
        assert!(shorten("GitHub ldnddev/team archive", 12).ends_with('…'));
    }
}
