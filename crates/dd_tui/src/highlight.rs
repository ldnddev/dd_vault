use std::sync::OnceLock;

use ldnddev_theme::{readable_on, Rgb};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;

use crate::theme::AppTheme;

struct Syntect {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
}

fn syntect() -> &'static Syntect {
    static CELL: OnceLock<Syntect> = OnceLock::new();
    CELL.get_or_init(|| Syntect {
        syntaxes: SyntaxSet::load_defaults_newlines(),
        themes: ThemeSet::load_defaults(),
    })
}

pub fn highlight_line(line: &str, theme: &AppTheme) -> Line<'static> {
    let st = syntect();
    let syntax = st
        .syntaxes
        .find_syntax_by_extension("md")
        .unwrap_or_else(|| st.syntaxes.find_syntax_plain_text());
    let syn_theme = st
        .themes
        .themes
        .get("base16-ocean.dark")
        .or_else(|| st.themes.themes.values().next());
    let Some(syn_theme) = syn_theme else {
        return Line::from(Span::styled(
            line.to_string(),
            Style::default().fg(theme.text_primary),
        ));
    };
    let prose = theme_rgb(theme.text_primary, (0, 0, 0));
    let background = theme_rgb(theme.body_background, (255, 255, 255));
    let default_fg = syn_theme
        .settings
        .foreground
        .map(|color| (color.r, color.g, color.b));
    let mut h = HighlightLines::new(syntax, syn_theme);
    let with_nl = if line.ends_with('\n') {
        line.to_string()
    } else {
        format!("{line}\n")
    };
    let ranges = match h.highlight_line(&with_nl, &st.syntaxes) {
        Ok(r) => r,
        Err(_) => {
            return Line::from(Span::styled(
                line.to_string(),
                Style::default().fg(theme.text_primary),
            ));
        }
    };
    let mut spans = Vec::new();
    for (style, text) in ranges {
        let text = text.trim_end_matches('\n');
        if text.is_empty() {
            continue;
        }
        spans.push(Span::styled(
            text.to_string(),
            syn_style_to_ratatui(style, default_fg, prose, background),
        ));
    }
    if spans.is_empty() {
        Line::from("")
    } else {
        Line::from(spans)
    }
}

fn syn_style_to_ratatui(
    style: syntect::highlighting::Style,
    default_fg: Option<(u8, u8, u8)>,
    prose: (u8, u8, u8),
    background: (u8, u8, u8),
) -> Style {
    let fg = (style.foreground.r, style.foreground.g, style.foreground.b);
    let (r, g, b) = if default_fg == Some(fg) {
        prose
    } else {
        tuned_syntax(fg, prose, background)
    };
    let mut s = Style::default().fg(Color::Rgb(r, g, b));
    if style.font_style.contains(FontStyle::BOLD) {
        s = s.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        s = s.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        s = s.add_modifier(Modifier::UNDERLINED);
    }
    s
}

fn tuned_syntax(
    color: (u8, u8, u8),
    prose: (u8, u8, u8),
    background: (u8, u8, u8),
) -> (u8, u8, u8) {
    let fixed = readable_on(
        Rgb::new(color.0, color.1, color.2),
        Rgb::new(prose.0, prose.1, prose.2),
        Rgb::new(background.0, background.1, background.2),
    );
    (fixed.r, fixed.g, fixed.b)
}

fn theme_rgb(color: Color, fallback: (u8, u8, u8)) -> (u8, u8, u8) {
    match color {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ldnddev_theme::{colors_from_str, contrast_ratio, map_palette, Rgb, ThemeSource};

    fn fixture(slug: &str) -> AppTheme {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ldnddev_theme/tests/fixtures/omarchy")
            .join(slug)
            .join("colors.toml");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        let colors = colors_from_str(&text).expect("colors");
        AppTheme::from_palette(map_palette(&colors), ThemeSource::Default)
    }

    fn span_colors(line: &Line) -> Vec<(u8, u8, u8)> {
        line.spans
            .iter()
            .map(|span| match span.style.fg {
                Some(Color::Rgb(r, g, b)) => (r, g, b),
                other => panic!("expected an rgb foreground, got {other:?}"),
            })
            .collect()
    }

    fn assert_readable(theme: &AppTheme, line: &str) {
        let background = theme_rgb(theme.body_background, (255, 255, 255));
        let painted = highlight_line(line, theme);
        let colors = span_colors(&painted);
        assert!(!colors.is_empty(), "{line}");
        for color in colors {
            assert_ne!(color, (0xC0, 0xC5, 0xCE), "ocean gray on {line:?}");
            let ratio = contrast_ratio(
                Rgb::new(color.0, color.1, color.2),
                Rgb::new(background.0, background.1, background.2),
            );
            assert!(
                ratio >= 4.5,
                "{color:?} on {background:?} is {ratio:.2}:1 for {line:?}"
            );
        }
    }

    fn assert_caret_and_selection(theme: &AppTheme) {
        let prose = theme_rgb(theme.text_primary, (0, 0, 0));
        let background = theme_rgb(theme.body_background, (255, 255, 255));
        let cursor = theme_rgb(theme.cursor, (0, 0, 0));
        let inverse = theme_rgb(theme.text_inverse, (255, 255, 255));
        let selected = theme_rgb(theme.selected_background, (255, 255, 255));
        let caret = contrast_ratio(
            Rgb::new(cursor.0, cursor.1, cursor.2),
            Rgb::new(inverse.0, inverse.1, inverse.2),
        );
        let selection = contrast_ratio(
            Rgb::new(prose.0, prose.1, prose.2),
            Rgb::new(selected.0, selected.1, selected.2),
        );
        let body = contrast_ratio(
            Rgb::new(prose.0, prose.1, prose.2),
            Rgb::new(background.0, background.1, background.2),
        );
        assert!(body >= 4.5, "prose {body:.2}");
        assert!(caret >= 4.5, "caret {caret:.2}");
        assert!(selection >= 4.5, "selection {selection:.2}");
    }

    #[test]
    fn prose_links_and_code_stay_readable_on_light_and_dark_themes() {
        let sample = "See [docs](https://example.com) and `code`.";
        let themes = [
            fixture("white"),
            fixture("catppuccin-latte"),
            fixture("tokyo-night"),
        ];
        for theme in &themes {
            assert_readable(theme, "Ordinary sentence.");
            assert_readable(theme, sample);
            assert_caret_and_selection(theme);
            let prose = theme_rgb(theme.text_primary, (0, 0, 0));
            let colors = span_colors(&highlight_line("Ordinary sentence.", theme));
            assert!(
                colors.contains(&prose),
                "prose should use the theme foreground {prose:?}, got {colors:?}"
            );
        }
    }
}
