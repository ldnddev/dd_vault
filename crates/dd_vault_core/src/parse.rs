//! Note metadata extracted from markdown + YAML frontmatter.

use serde_yaml::Value;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedNote {
    pub title: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub headings: Vec<ParsedHeading>,
    pub links: Vec<ParsedLink>,
    pub body: String,
    pub frontmatter_json: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedHeading {
    pub level: i32,
    pub text: String,
    pub line: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Wiki,
    Md,
    Embed,
    /// `http`, `https`, or `mailto`. Opened in the default app, not as a note.
    Url,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedLink {
    pub dst_raw: String,
    pub dst_heading: Option<String>,
    pub kind: LinkKind,
    /// 1-based line in the string passed to the parser. `0` when unknown.
    pub line: i32,
}

/// `inline_tags` is the default. Set it false for `frontmatter_tags_only`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseOptions {
    pub inline_tags: bool,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self { inline_tags: true }
    }
}

pub fn parse_note(rel: &Path, src: &str) -> ParsedNote {
    parse_note_with(rel, src, ParseOptions::default())
}

pub fn parse_note_with(rel: &Path, src: &str, opts: ParseOptions) -> ParsedNote {
    let stem = rel
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("untitled")
        .to_string();
    let (fm, body) = split_frontmatter(src);
    let mut aliases = Vec::new();
    let mut tags = Vec::new();
    let mut title_fm = None;
    let mut fm_json = "{}".to_string();
    if let Some(raw) = fm {
        if let Ok(val) = serde_yaml::from_str::<Value>(&raw) {
            fm_json = serde_json::to_string(&val).unwrap_or_else(|_| "{}".into());
            if let Some(t) = val.get("title").and_then(Value::as_str) {
                title_fm = Some(t.to_string());
            }
            aliases.extend(string_list(&val, "aliases"));
            tags.extend(string_list(&val, "tags"));
        }
    }
    let headings = parse_headings(body);
    let title = title_fm
        .or_else(|| {
            headings
                .iter()
                .find(|h| h.level == 1)
                .map(|h| h.text.clone())
        })
        .unwrap_or(stem);
    if opts.inline_tags {
        tags.extend(parse_hash_tags(body));
    }
    tags.sort();
    tags.dedup();
    let mut links = parse_wikilinks(body);
    links.extend(parse_md_links(body));
    let base = leading_newlines(src, body);
    if base > 0 {
        for link in &mut links {
            if link.line > 0 {
                link.line += base;
            }
        }
    }
    ParsedNote {
        title,
        aliases,
        tags,
        headings,
        links,
        body: body.to_string(),
        frontmatter_json: fm_json,
    }
}

fn leading_newlines(src: &str, body: &str) -> i32 {
    let Some(offset) = src.len().checked_sub(body.len()) else {
        return 0;
    };
    if !src.is_char_boundary(offset) || &src[offset..] != body {
        return 0;
    }
    src[..offset].bytes().filter(|byte| *byte == b'\n').count() as i32
}

fn line_number(chars: &[char], index: usize) -> i32 {
    1 + chars
        .iter()
        .take(index.min(chars.len()))
        .filter(|ch| **ch == '\n')
        .count() as i32
}

fn string_list(val: &Value, key: &str) -> Vec<String> {
    match val.get(key) {
        Some(Value::Sequence(seq)) => seq.iter().filter_map(yaml_scalar).collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        Some(other) => yaml_scalar(other).into_iter().collect(),
        None => Vec::new(),
    }
}

/// Frontmatter tags are stored as written, including all-digit values.
fn yaml_scalar(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn split_frontmatter(src: &str) -> (Option<String>, &str) {
    let Some(rest) = src.strip_prefix("---") else {
        return (None, src);
    };
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    if let Some(end) = rest.find("\n---") {
        let fm = rest[..end].to_string();
        let after = rest[end + 4..]
            .strip_prefix('\n')
            .unwrap_or(&rest[end + 4..]);
        return (Some(fm), after);
    }
    (None, src)
}

fn parse_headings(body: &str) -> Vec<ParsedHeading> {
    body.lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let line = line.trim_end();
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
                let text = line[hashes + 1..].trim().to_string();
                if text.is_empty() {
                    return None;
                }
                Some(ParsedHeading {
                    level: hashes as i32,
                    text,
                    line: (i + 1) as i32,
                })
            } else {
                None
            }
        })
        .collect()
}

fn parse_hash_tags(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let ranges = code_ranges(body);
    let mut tags = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#' && !in_code(&ranges, i) {
            let start_ok = i == 0 || chars[i - 1].is_ascii_whitespace();
            if start_ok {
                let mut j = i + 1;
                while j < chars.len() && is_tag_char(chars[j]) && !in_code(&ranges, j) {
                    j += 1;
                }
                if j > i + 1 {
                    let tag: String = chars[i + 1..j].iter().collect();
                    // A letter anywhere, not a leading letter: `#3d` stays, `#211` does not.
                    // Hex-looking names are kept when they contain a letter.
                    if tag.chars().any(|c| c.is_ascii_alphabetic()) {
                        tags.push(tag);
                    }
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    tags
}

fn is_tag_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '/'
}

fn in_code(ranges: &[(usize, usize)], index: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| index >= *start && index < *end)
}

/// Fenced and inline code spans, as char offsets into `src`.
/// Shared with link rewriting so both skip the same ranges.
pub(crate) fn code_ranges(src: &str) -> Vec<(usize, usize)> {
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
        if in_code(&ranges, index) {
            index += 1;
            continue;
        }
        if chars[index] != '`' {
            index += 1;
            continue;
        }
        let mut len = 0usize;
        while index + len < n && chars[index + len] == '`' && !in_code(&ranges, index + len) {
            len += 1;
        }
        let mut cursor = index + len;
        let mut closed = false;
        while cursor < n && !in_code(&ranges, cursor) {
            // CommonMark code spans are inline: a blank line ends the paragraph
            // and leaves an unmatched opener as ordinary text.
            if chars[cursor] == '\n' && next_line_is_blank(&chars, cursor) {
                break;
            }
            if chars[cursor] == '`' {
                let mut run = 0usize;
                while cursor + run < n
                    && chars[cursor + run] == '`'
                    && !in_code(&ranges, cursor + run)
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

/// True when the line after the newline at `newline` is empty or only spaces and tabs.
fn next_line_is_blank(chars: &[char], newline: usize) -> bool {
    let mut index = newline + 1;
    while index < chars.len() && matches!(chars[index], ' ' | '\t' | '\r') {
        index += 1;
    }
    index >= chars.len() || chars[index] == '\n'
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

pub(crate) fn overlaps(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges
        .iter()
        .any(|(left, right)| start < *right && *left < end)
}

/// A wikilink or local markdown link with char offsets into `src`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocatedLink {
    pub start: usize,
    pub end: usize,
    pub link: ParsedLink,
}

/// Link covering `cursor` (char index), if any.
pub fn link_at(src: &str, cursor: usize) -> Option<ParsedLink> {
    located_links(src)
        .into_iter()
        .find(|l| cursor >= l.start && cursor < l.end)
        .map(|l| l.link)
}

pub fn located_links(src: &str) -> Vec<LocatedLink> {
    let ranges = code_ranges(src);
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        if i + 1 < n && chars[i] == '[' && chars[i + 1] == '[' {
            let embed = i > 0 && chars[i - 1] == '!';
            if let Some(rel) = chars[i + 2..]
                .windows(2)
                .position(|w| w[0] == ']' && w[1] == ']')
            {
                let inner_end = i + 2 + rel;
                let inner: String = chars[i + 2..inner_end].iter().collect();
                let start = if embed { i - 1 } else { i };
                let end = inner_end + 2;
                if let Some(link) = parse_wiki_target(&inner, embed) {
                    out.push(LocatedLink { start, end, link });
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    i = 0;
    while i < n {
        if chars[i] == '[' && !(i + 1 < n && chars[i + 1] == '[') {
            if let Some(br) = chars[i + 1..].iter().position(|&c| c == ']') {
                let close = i + 1 + br;
                if close + 1 < n && chars[close + 1] == '(' {
                    if let Some(pr) = chars[close + 2..].iter().position(|&c| c == ')') {
                        let url_e = close + 2 + pr;
                        let url: String = chars[close + 2..url_e].iter().collect();
                        let url = url.trim();
                        if let Some(link) = parse_md_target(url) {
                            out.push(LocatedLink {
                                start: i,
                                end: url_e + 1,
                                link,
                            });
                        }
                        i = url_e + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out.extend(scan_bare_urls(&chars, &out));
    for link in &mut out {
        link.link.line = line_number(&chars, link.start);
    }
    out.retain(|link| !overlaps(&ranges, link.start, link.end));
    out.sort_by_key(|l| l.start);
    out
}

/// True when `path` ends with `suffix` on whole folder boundaries.
///
/// `projects/dd-launcher/README.md` matches `dd-launcher/README`.
/// `xdd-launcher/README.md` does not. Comparison is case-sensitive.
/// The last component may omit `.md`.
pub(crate) fn suffix_note_match(path: &str, suffix: &str) -> bool {
    let Some(suf_parts) = suffix_parts(suffix) else {
        return false;
    };
    let path_parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if suf_parts.is_empty() || path_parts.len() < suf_parts.len() {
        return false;
    }
    let start = path_parts.len() - suf_parts.len();
    for (offset, part) in suf_parts.iter().enumerate().take(suf_parts.len() - 1) {
        if path_parts[start + offset] != part.as_str() {
            return false;
        }
    }
    file_component_eq(path_parts[path_parts.len() - 1], suf_parts.last().unwrap())
}

fn suffix_parts(suffix: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    for part in suffix.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            other => parts.push(other.to_string()),
        }
    }
    (parts.len() >= 2).then_some(parts)
}

fn file_component_eq(path_file: &str, suffix_file: &str) -> bool {
    path_file == suffix_file
        || path_file.strip_suffix(".md") == Some(suffix_file)
        || suffix_file.strip_suffix(".md") == Some(path_file)
}

pub fn is_external_url(url: &str) -> bool {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn parse_wiki_target(inner: &str, embed: bool) -> Option<ParsedLink> {
    let (target, _alias) = match inner.split_once('|') {
        Some((t, a)) => (t.trim(), Some(a.trim())),
        None => (inner.trim(), None),
    };
    let (dst, heading) = match target.split_once('#') {
        Some((d, h)) => (d.trim().to_string(), Some(h.trim().to_string())),
        None => (target.to_string(), None),
    };
    if dst.is_empty() {
        return None;
    }
    Some(ParsedLink {
        dst_raw: dst,
        dst_heading: heading,
        kind: if embed {
            LinkKind::Embed
        } else {
            LinkKind::Wiki
        },
        line: 0,
    })
}

fn parse_md_target(url: &str) -> Option<ParsedLink> {
    if url.starts_with('#') {
        return None;
    }
    if is_external_url(url) {
        return Some(ParsedLink {
            dst_raw: url.to_string(),
            dst_heading: None,
            kind: LinkKind::Url,
            line: 0,
        });
    }
    let (dst, heading) = match url.split_once('#') {
        Some((d, h)) => (d.trim().to_string(), Some(h.trim().to_string())),
        None => (url.to_string(), None),
    };
    if dst.ends_with(".md") || dst.contains('/') || !dst.contains(':') {
        Some(ParsedLink {
            dst_raw: dst,
            dst_heading: heading,
            kind: LinkKind::Md,
            line: 0,
        })
    } else {
        None
    }
}

fn scan_bare_urls(chars: &[char], existing: &[LocatedLink]) -> Vec<LocatedLink> {
    let n = chars.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        let scheme_len = bare_scheme_len(&chars[i..]);
        if scheme_len == 0 || existing.iter().any(|l| i >= l.start && i < l.end) {
            i += 1;
            continue;
        }
        let mut j = i + scheme_len;
        while j < n {
            let c = chars[j];
            if c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '|') {
                break;
            }
            j += 1;
        }
        j = trim_url_tail(chars, i, j);
        if j > i + scheme_len {
            let url: String = chars[i..j].iter().collect();
            out.push(LocatedLink {
                start: i,
                end: j,
                link: ParsedLink {
                    dst_raw: url,
                    dst_heading: None,
                    kind: LinkKind::Url,
                    line: 0,
                },
            });
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

fn bare_scheme_len(chars: &[char]) -> usize {
    let head: String = chars.iter().take(8).collect();
    let head = head.to_ascii_lowercase();
    if head.starts_with("https://") {
        8
    } else if head.starts_with("http://") || head.starts_with("mailto:") {
        7
    } else {
        0
    }
}

fn trim_url_tail(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start {
        let c = chars[end - 1];
        if matches!(c, '.' | ',' | ';' | '!' | '?') {
            end -= 1;
            continue;
        }
        if c == ')' {
            let opens = chars[start..end].iter().filter(|ch| **ch == '(').count();
            let closes = chars[start..end].iter().filter(|ch| **ch == ')').count();
            if closes > opens {
                end -= 1;
                continue;
            }
        }
        break;
    }
    end
}

fn parse_wikilinks(body: &str) -> Vec<ParsedLink> {
    located_links(body)
        .into_iter()
        .filter(|l| matches!(l.link.kind, LinkKind::Wiki | LinkKind::Embed))
        .map(|l| l.link)
        .collect()
}

fn parse_md_links(body: &str) -> Vec<ParsedLink> {
    located_links(body)
        .into_iter()
        .filter(|link| link.link.kind == LinkKind::Md)
        .map(|link| link.link)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn title_from_frontmatter_then_h1() {
        let p = parse_note(
            Path::new("n.md"),
            "---\ntitle: FM\naliases:\n  - Alt\ntags: [a, b]\n---\n# Heading\n#tagC\n",
        );
        assert_eq!(p.title, "FM");
        assert_eq!(p.aliases, vec!["Alt"]);
        assert!(p.tags.contains(&"a".to_string()));
        assert!(p.tags.contains(&"tagC".to_string()));
        assert_eq!(p.headings[0].text, "Heading");
    }

    #[test]
    fn wikilinks_inside_code_are_not_links() {
        let src = "See [[Real]] and `[[Hidden]]`\n```\n[[Fenced]]\n```\n[[YYYY]]\n";
        let note = parse_note(Path::new("n.md"), src);
        let raws: Vec<_> = note
            .links
            .iter()
            .map(|link| link.dst_raw.as_str())
            .collect();
        assert!(raws.contains(&"Real"), "{raws:?}");
        assert!(raws.contains(&"YYYY"), "{raws:?}");
        assert!(!raws.contains(&"Hidden"), "{raws:?}");
        assert!(!raws.contains(&"Fenced"), "{raws:?}");
        assert!(link_at(src, src.find("Hidden").unwrap()).is_none());
        assert_eq!(
            link_at(src, src.find("YYYY").unwrap()).unwrap().dst_raw,
            "YYYY"
        );
    }

    #[test]
    fn unmatched_backtick_does_not_hide_a_later_link() {
        // Three backticks on the first line: one span closes, the last tick does not.
        // A blank line ends that paragraph, so the later link and tag stay visible.
        let src = "(Source: `tickets/174/PLAN.md` `10 entries 10 to 12\n\nSee [stack](../../memories/ldnddev-stack.md) #kept\n\nLater `note`.\n";
        let note = parse_note(Path::new("projects/dd-airraid/README.md"), src);
        let raws: Vec<_> = note
            .links
            .iter()
            .map(|link| link.dst_raw.as_str())
            .collect();
        assert!(
            raws.contains(&"../../memories/ldnddev-stack.md"),
            "{raws:?}"
        );
        assert!(note.tags.contains(&"kept".to_string()), "{:?}", note.tags);
        assert!(link_at(src, src.find("ldnddev-stack").unwrap()).is_some());
    }

    #[test]
    fn code_span_can_span_lines_inside_one_paragraph() {
        let src = "See `code\n[[Hidden]] and [x](hidden.md) #secret` and [[Real]] #shown.\n";
        let note = parse_note(Path::new("n.md"), src);
        let raws: Vec<_> = note
            .links
            .iter()
            .map(|link| link.dst_raw.as_str())
            .collect();
        assert!(raws.contains(&"Real"), "{raws:?}");
        assert!(!raws.contains(&"Hidden"), "{raws:?}");
        assert!(!raws.contains(&"hidden.md"), "{raws:?}");
        assert!(note.tags.contains(&"shown".to_string()), "{:?}", note.tags);
        assert!(
            !note.tags.contains(&"secret".to_string()),
            "{:?}",
            note.tags
        );
    }

    #[test]
    fn suffix_match_uses_whole_folder_boundaries() {
        assert!(suffix_note_match(
            "projects/dd-launcher/README.md",
            "dd-launcher/README"
        ));
        assert!(!suffix_note_match(
            "xdd-launcher/README.md",
            "dd-launcher/README"
        ));
        assert!(!suffix_note_match(
            "projects/dd-launcher/README.md",
            "launcher/README"
        ));
        assert!(!suffix_note_match(
            "projects/dd-launcher/README.md",
            "DD-launcher/README"
        ));
        assert!(suffix_note_match(
            "projects/dd-launcher/README.md",
            "dd-launcher/README.md"
        ));
    }

    #[test]
    fn wikilinks_and_embeds() {
        let p = parse_note(
            Path::new("n.md"),
            "See [[Inbox#Tasks|box]] and ![[Other]] and [x](foo.md).",
        );
        assert!(p
            .links
            .iter()
            .any(|l| l.kind == LinkKind::Wiki && l.dst_raw == "Inbox"));
        assert!(p
            .links
            .iter()
            .any(|l| l.kind == LinkKind::Embed && l.dst_raw == "Other"));
        assert!(p
            .links
            .iter()
            .any(|l| l.kind == LinkKind::Md && l.dst_raw == "foo.md"));
    }

    #[test]
    fn link_at_finds_wiki_and_markdown() {
        let src = "See [[Inbox#Tasks|box]] and [x](foo.md).";
        let wiki = link_at(src, src.find("Inbox").expect("inbox")).expect("wiki");
        assert_eq!(wiki.dst_raw, "Inbox");
        assert_eq!(wiki.dst_heading.as_deref(), Some("Tasks"));
        let md = link_at(src, src.find("foo.md").expect("md")).expect("md");
        assert_eq!(md.dst_raw, "foo.md");
        assert!(link_at(src, 0).is_none());
    }

    #[test]
    fn inline_tag_needs_a_letter_and_skips_code() {
        let note = parse_note(
            Path::new("n.md"),
            "---\ntags: [123, godot]\n---\n#211 #65 #3d #1080p #godot #d7e0e3 #c0ffee\n`#secret`\n```\n#fenced\n```\n",
        );
        let tags = note.tags;
        assert!(tags.contains(&"123".to_string()), "frontmatter {tags:?}");
        assert!(tags.contains(&"godot".to_string()), "{tags:?}");
        assert!(tags.contains(&"3d".to_string()), "{tags:?}");
        assert!(tags.contains(&"1080p".to_string()), "{tags:?}");
        assert!(tags.contains(&"d7e0e3".to_string()), "{tags:?}");
        assert!(tags.contains(&"c0ffee".to_string()), "{tags:?}");
        assert!(!tags.contains(&"211".to_string()), "{tags:?}");
        assert!(!tags.contains(&"65".to_string()), "{tags:?}");
        assert!(!tags.contains(&"secret".to_string()), "{tags:?}");
        assert!(!tags.contains(&"fenced".to_string()), "{tags:?}");
    }

    #[test]
    fn frontmatter_only_keeps_frontmatter_tags() {
        let note = parse_note_with(
            Path::new("n.md"),
            "---\ntags: [123]\n---\n#godot #211\n",
            ParseOptions { inline_tags: false },
        );
        assert_eq!(note.tags, vec!["123".to_string()]);
    }

    #[test]
    fn link_at_finds_urls() {
        let src = "See [docs](https://example.com/a) and https://example.com/b.";
        let labeled = link_at(src, src.find("docs").unwrap()).unwrap();
        assert_eq!(labeled.kind, LinkKind::Url);
        assert_eq!(labeled.dst_raw, "https://example.com/a");
        let bare = link_at(src, src.find("example.com/b").unwrap()).unwrap();
        assert_eq!(bare.dst_raw, "https://example.com/b");
        assert!(!bare.dst_raw.ends_with('.'));
    }
}
