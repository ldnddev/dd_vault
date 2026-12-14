use crate::{
    char_at_display, display_col, display_width, wrap_row_starts, Action, Editor, Key, Mode,
};

fn ed(text: &str) -> Editor {
    let mut e = Editor::empty();
    if !text.is_empty() {
        e.handle(Key::Char('i'));
        for c in text.chars() {
            if c == '\n' {
                e.handle(Key::Enter);
            } else {
                e.handle(Key::Char(c));
            }
        }
        e.handle(Key::Esc);
        e.handle(Key::Char('g'));
        e.handle(Key::Char('g'));
        e.dirty = false;
    }
    e
}

#[test]
fn insert_arrows_move_caret() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    for c in ['a', 'b', 'c'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.cursor_line_col(), (0, 3));
    e.handle(Key::Left);
    e.handle(Key::Left);
    assert_eq!(e.cursor_line_col(), (0, 1));
    e.handle(Key::Char('X'));
    assert_eq!(e.text(), "aXbc");
    e.handle(Key::End);
    assert_eq!(e.cursor_line_col(), (0, 4));
    e.handle(Key::Home);
    assert_eq!(e.cursor_line_col(), (0, 0));
}

#[test]
fn insert_and_escape_to_normal() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    assert_eq!(e.mode, Mode::Insert);
    e.handle(Key::Char('h'));
    e.handle(Key::Char('i'));
    e.handle(Key::Esc);
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.text(), "hi");
}

#[test]
fn hjkl_and_line_ends() {
    let mut e = ed("ab\ncd");
    e.handle(Key::Char('l'));
    assert_eq!(e.cursor_line_col(), (0, 1));
    e.handle(Key::Char('j'));
    assert_eq!(e.cursor_line_col(), (1, 1));
    e.handle(Key::Char('0'));
    assert_eq!(e.cursor_line_col(), (1, 0));
    e.handle(Key::Char('$'));
    assert_eq!(e.cursor_line_col(), (1, 1));
}

#[test]
fn dd_yy_p_and_undo() {
    let mut e = ed("one\ntwo\nthree");
    e.handle(Key::Char('y'));
    e.handle(Key::Char('y'));
    e.handle(Key::Char('j'));
    e.handle(Key::Char('p'));
    let text = e.text();
    assert!(
        text.contains("one\ntwo\none\n") || text.starts_with("one\ntwo\none"),
        "{text}"
    );
    e.handle(Key::Char('g'));
    e.handle(Key::Char('g'));
    e.handle(Key::Char('d'));
    e.handle(Key::Char('d'));
    assert!(!e.text().starts_with("one"));
    e.handle(Key::Char('u'));
    assert!(
        e.text().starts_with("one") || e.text().contains("one"),
        "{}",
        e.text()
    );
}

#[test]
fn yy_copies_to_clipboard_action() {
    let mut e = ed("one\ntwo");
    assert_eq!(e.handle(Key::Char('y')), Action::None);
    assert_eq!(
        e.handle(Key::Char('y')),
        Action::CopyClipboard("one\n".into())
    );
}

#[test]
fn motion_and_visual_yank_copy_clipboard() {
    let mut e = ed("foo bar");
    assert_eq!(e.handle(Key::Char('y')), Action::None);
    assert_eq!(
        e.handle(Key::Char('w')),
        Action::CopyClipboard("foo ".into())
    );

    let mut e = ed("hello");
    e.handle(Key::Char('v'));
    e.handle(Key::Char('l'));
    e.handle(Key::Char('l'));
    assert_eq!(
        e.handle(Key::Char('y')),
        Action::CopyClipboard("hel".into())
    );
    assert_eq!(e.mode, Mode::Normal);
}

#[test]
fn delete_stays_off_the_system_clipboard() {
    let mut e = ed("one\ntwo");
    assert_eq!(e.handle(Key::Char('d')), Action::None);
    assert_eq!(e.handle(Key::Char('d')), Action::None);
    assert!(!e.text().starts_with("one"));
}

#[test]
fn word_motions() {
    let mut e = ed("foo bar");
    e.handle(Key::Char('w'));
    assert_eq!(e.cursor_line_col(), (0, 4));
    e.handle(Key::Char('b'));
    assert_eq!(e.cursor_line_col(), (0, 0));
    e.handle(Key::Char('e'));
    assert_eq!(e.cursor_line_col(), (0, 2));
}

#[test]
fn search_finds_text() {
    let mut e = ed("alpha beta alpha");
    e.handle(Key::Char('/'));
    for c in ['b', 'e', 't', 'a'] {
        e.handle(Key::Char(c));
    }
    e.handle(Key::Enter);
    assert_eq!(e.cursor_line_col(), (0, 6));
    e.handle(Key::Char('n'));
}

#[test]
fn insert_snippet_is_one_undo() {
    let mut e = Editor::empty();
    e.insert_snippet("XY");
    assert_eq!(e.text(), "XY");
    e.handle(Key::Char('u'));
    assert_eq!(e.text(), "");
}

#[test]
fn paste_text_is_one_undo_and_drops_escape() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    assert!(e.paste_text("ab\r\ncd\u{1b}e[["));
    assert_eq!(e.mode, Mode::Insert);
    assert_eq!(e.text(), "ab\ncde[[");
    e.handle(Key::Esc);
    e.handle(Key::Char('u'));
    assert_eq!(e.text(), "");
}

#[test]
fn paste_on_the_command_line_stays_one_line() {
    let mut e = ed("x");
    e.handle(Key::Char(':'));
    assert!(e.paste_text("wq\nextra"));
    assert_eq!(e.cmdline, "wqextra");
    assert_eq!(e.text(), "x");
}

#[test]
fn command_w_requests_save() {
    let mut e = ed("x");
    e.handle(Key::Char(':'));
    e.handle(Key::Char('w'));
    assert_eq!(e.handle(Key::Enter), Action::Save);
}

#[test]
fn command_line_caret_inserts_before_the_end() {
    let mut e = ed("x");
    e.handle(Key::Char(':'));
    e.handle(Key::Char('w'));
    e.handle(Key::Char('q'));
    e.handle(Key::Left);
    e.handle(Key::Char('x'));
    assert_eq!(e.cmdline, "wxq");
    e.handle(Key::Home);
    e.handle(Key::Delete);
    assert_eq!(e.cmdline, "xq");
    e.handle(Key::End);
    e.handle(Key::Backspace);
    assert_eq!(e.cmdline, "x");
}

#[test]
fn command_git_subcommands() {
    use crate::GitOp;
    let mut e = ed("x");
    e.handle(Key::Char(':'));
    for c in ['g', 'i', 't', ' ', 'p', 'u', 'l', 'l'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::Git(GitOp::Pull));

    e.handle(Key::Char(':'));
    for c in ['g', 'i', 't', ' ', 'p', 'u', 's', 'h'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::Git(GitOp::Push));

    e.handle(Key::Char(':'));
    for c in ['g', 'i', 't', ' ', 'c', 'o', 'm', 'm', 'i', 't'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::Git(GitOp::Commit));

    e.handle(Key::Char(':'));
    for c in ['g', 'i', 't'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::Git(GitOp::Status));

    e.handle(Key::Char(':'));
    for c in ['d', 'a', 'i', 'l', 'y'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::Daily);

    e.handle(Key::Char(':'));
    for c in ['a', 'i'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::AiToggle);
    e.handle(Key::Char(':'));
    for c in ['a', 'i', ' ', 'o', 'n'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::AiOn);
    e.handle(Key::Char(':'));
    for c in ['a', 'i', ' ', 'h', 'i'] {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::AiPrompt("hi".into()));
    e.handle(Key::Char(':'));
    for c in "ai provider openrouter".chars() {
        e.handle(Key::Char(c));
    }
    assert_eq!(
        e.handle(Key::Enter),
        Action::AiProvider("openrouter".into())
    );
    e.handle(Key::Char(':'));
    for c in "ai provider".chars() {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::AiProvider(String::new()));
    e.handle(Key::Char(':'));
    for c in "ai key".chars() {
        e.handle(Key::Char(c));
    }
    assert_eq!(e.handle(Key::Enter), Action::AiKey(None));
    e.handle(Key::Char(':'));
    for c in "ai key sk-or-v1-abc".chars() {
        e.handle(Key::Char(c));
    }
    assert_eq!(
        e.handle(Key::Enter),
        Action::AiKey(Some("sk-or-v1-abc".into()))
    );
    e.handle(Key::Char(':'));
    for c in "ai model openrouter/auto".chars() {
        e.handle(Key::Char(c));
    }
    assert_eq!(
        e.handle(Key::Enter),
        Action::AiModel(Some("openrouter/auto".into()))
    );
}

#[test]
fn click_to_places_caret() {
    let mut e = ed("abcd\nefgh");
    e.click_to(1, 2);
    assert_eq!(e.cursor_line_col(), (1, 2));
    assert_eq!(e.mode, Mode::Normal);
}

#[test]
fn mouse_drag_selects_visual() {
    let mut e = ed("abcd\nefgh");
    e.begin_mouse_select(0, 1, false);
    e.update_mouse_select(1, 2);
    assert_eq!(e.mode, Mode::Visual);
    let (a, b) = e.visual_highlight().expect("sel");
    assert!(b > a, "{a} {b}");
    e.finish_mouse_select();
    assert_eq!(e.mode, Mode::Visual);
}

#[test]
fn mouse_click_without_drag_is_not_visual() {
    let mut e = ed("abcd");
    e.begin_mouse_select(0, 2, false);
    e.finish_mouse_select();
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.cursor_line_col(), (0, 2));
}

#[test]
fn visual_delete() {
    let mut e = ed("abcd");
    e.handle(Key::Char('v'));
    e.handle(Key::Char('l'));
    e.handle(Key::Char('d'));
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(e.text(), "cd");
}

#[test]
fn save_roundtrip() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("n.md");
    std::fs::write(&path, "hello\n").expect("write");
    let mut e = Editor::open(path.clone(), "n.md".into()).expect("open");
    e.handle(Key::Char('$'));
    e.handle(Key::Char('a'));
    e.handle(Key::Char('!'));
    e.handle(Key::Esc);
    e.save_to_disk().expect("save");
    let body = std::fs::read_to_string(&path).expect("read");
    assert!(body.contains("hello"), "{body}");
    assert!(body.contains('!'), "{body}");
}

#[test]
fn reload_from_disk_picks_up_external_edit() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = dir.path().join("n.md");
    std::fs::write(&path, "one\n").expect("write");
    let mut e = Editor::open(path.clone(), "n.md".into()).expect("open");
    e.handle(Key::Char('l'));
    std::fs::write(&path, "two\nthree\n").expect("rewrite");
    e.reload_from_disk().expect("reload");
    assert_eq!(e.text(), "two\nthree\n");
    assert!(!e.dirty);
}

#[test]
fn gf_and_enter_request_follow_link() {
    let mut e = ed("See [[Inbox]] now");
    let at = "See [[In".chars().count();
    e.restore_view(at, 0, 0);
    assert_eq!(e.handle(Key::Char('g')), Action::None);
    assert_eq!(
        e.handle(Key::Char('f')),
        Action::FollowLink { from_gf: true }
    );
    assert_eq!(e.handle(Key::Enter), Action::FollowLink { from_gf: false });
    assert_eq!(e.handle(Key::Char('g')), Action::None);
    assert_eq!(e.handle(Key::Char('x')), Action::OpenExternal);
}

#[test]
fn marks_jump() {
    let mut e = ed("aa\nbb\ncc");
    e.handle(Key::Char('j'));
    e.handle(Key::Char('m'));
    e.handle(Key::Char('a'));
    e.handle(Key::Char('g'));
    e.handle(Key::Char('g'));
    e.handle(Key::Char('`'));
    e.handle(Key::Char('a'));
    assert_eq!(e.cursor_line_col().0, 1);
}

#[test]
fn wrap_breaks_before_a_word_that_does_not_fit() {
    let line = "AAA AAA AAAAA AA AAAAAA";
    let starts = wrap_row_starts(line, 10);
    let chars: Vec<char> = line.chars().collect();
    let mut rows = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(chars.len());
        rows.push(chars[start..end].iter().collect::<String>());
    }
    assert_eq!(rows, vec!["AAA AAA ", "AAAAA AA ", "AAAAAA"]);
    let long = "AAAAAAAAAAAAAAAAAAAA    AAA";
    let starts = wrap_row_starts(long, 20);
    assert_eq!(starts, vec![0, 20]);
}

#[test]
fn wrap_keeps_caret_row_on_screen() {
    let mut e = ed(&"a".repeat(25));
    e.handle(Key::Char('$'));
    assert_eq!(e.cursor_line_col(), (0, 24));
    e.ensure_scroll_wrapped(2, 10);
    assert_eq!(e.scroll, 0);
    assert_eq!(e.scroll_off, 1);
}

#[test]
fn wrap_insert_past_full_row_gets_its_own_row() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    for _ in 0..10 {
        e.handle(Key::Char('a'));
    }
    assert_eq!(e.cursor_line_col(), (0, 10));
    e.ensure_scroll_wrapped(1, 10);
    assert_eq!(e.scroll, 0);
    assert_eq!(e.scroll_off, 1);
    e.ensure_scroll_wrapped(2, 10);
    assert_eq!(e.scroll_off, 0);
}

#[test]
fn wrap_hit_maps_screen_row_to_column() {
    let e = ed(&format!("{}\n{}", "a".repeat(25), "bbb"));
    assert_eq!(e.hit_wrapped(0, 3, 10), (0, 3));
    assert_eq!(e.hit_wrapped(1, 0, 10), (0, 10));
    assert_eq!(e.hit_wrapped(2, 4, 10), (0, 24));
    assert_eq!(e.hit_wrapped(3, 1, 10), (1, 1));
}

#[test]
fn wrap_scroll_moves_by_visual_rows() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    for _ in 0..50 {
        e.handle(Key::Char('a'));
    }
    e.handle(Key::Esc);
    e.handle(Key::Char('0'));
    e.handle(Key::Char('2'));
    e.handle(Key::Char('0'));
    e.handle(Key::Char('l'));
    assert_eq!(e.cursor_line_col(), (0, 20));
    e.ensure_scroll_wrapped(3, 10);
    assert_eq!(e.scroll_off, 0);
    e.scroll_wrapped(1, 3, 10);
    assert_eq!(e.scroll, 0);
    assert_eq!(e.scroll_off, 1);
    e.scroll_wrapped(20, 3, 10);
    assert_eq!(e.scroll_off, 2);
}

#[test]
fn mouse_scroll_can_leave_caret() {
    let mut e = ed("a\nb\nc\nd\ne\nf");
    e.scroll_wrapped(3, 2, usize::MAX);
    assert_eq!(e.scroll, 3);
    assert_eq!(e.cursor_line_col().0, 0);
    assert!(!e.follow_caret);
    e.handle(Key::Char('j'));
    assert!(e.follow_caret);
    e.ensure_scroll_wrapped(2, usize::MAX);
    assert_eq!(e.cursor_line_col().0, 1);
    assert_eq!(e.scroll, 1);
}

#[test]
fn unwrapped_scroll_still_tracks_buffer_lines() {
    let mut e = ed("a\nb\nc\nd\ne");
    e.handle(Key::Char('G'));
    e.scroll_off = 4;
    e.ensure_scroll_wrapped(2, usize::MAX);
    assert_eq!(e.scroll, 3);
    assert_eq!(e.scroll_off, 0);
    assert_eq!(e.visual_len(usize::MAX), 5);
    assert_eq!(e.visual_origin(usize::MAX), 3);
}

#[test]
fn display_widths_cover_tabs_wide_text_emoji_and_marks() {
    assert_eq!(display_width("\t"), 8);
    assert_eq!(char_at_display("\tX", 3), 0);
    assert_eq!(char_at_display("\tX", 8), 1);
    assert_eq!(display_width("東京"), 4);
    assert_eq!(char_at_display("東京", 1), 0);
    assert_eq!(char_at_display("東京", 2), 1);
    assert_eq!(display_width("😀"), 2);
    assert_eq!(char_at_display("😀!", 1), 0);
    assert_eq!(char_at_display("😀!", 2), 1);
    let marked = "e\u{0301}z";
    assert_eq!(display_width(marked), 2);
    assert_eq!(char_at_display(marked, 0), 0);
    assert_eq!(wrap_row_starts("東京東京", 4), vec![0, 2]);
}

#[test]
fn pan_keeps_a_200_column_caret_on_screen() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    for _ in 0..200 {
        e.handle(Key::Char('a'));
    }
    e.handle(Key::Esc);
    e.ensure_scroll_x(20);
    let (line, col) = e.cursor_line_col();
    let caret = display_col(&e.line(line), col);
    assert!(e.scroll_x > 150, "scroll_x {}", e.scroll_x);
    assert!(caret >= e.scroll_x);
    assert!(caret < e.scroll_x + 20);
    e.handle(Key::Char('v'));
    e.handle(Key::Char('h'));
    assert_eq!(e.mode, Mode::Visual);
    e.ensure_scroll_x(20);
    let (line, col) = e.cursor_line_col();
    let caret = display_col(&e.line(line), col);
    assert!(caret >= e.scroll_x && caret < e.scroll_x + 20);
}

#[test]
fn mouse_hits_use_display_columns() {
    let tab = ed("\tnext");
    assert_eq!(tab.hit_wrapped(0, 3, usize::MAX).1, 0);
    assert_eq!(tab.hit_wrapped(0, 8, usize::MAX).1, 1);
    let e = ed("東京😀\t");
    assert_eq!(e.hit_wrapped(0, 1, usize::MAX).1, 0);
    assert_eq!(e.hit_wrapped(0, 2, usize::MAX).1, 1);
    assert_eq!(e.hit_wrapped(0, 5, usize::MAX).1, 2);
    // The tab starts at column 6, so the next stop makes it two cells wide.
    let tab_at = display_width("東京😀");
    assert_eq!(e.hit_wrapped(0, tab_at, usize::MAX).1, 3);
    assert_eq!(e.hit_wrapped(0, tab_at + 1, usize::MAX).1, 3);
    assert_eq!(e.hit_wrapped(0, tab_at + 2, usize::MAX).1, 4);
}

#[test]
fn splice_document_keeps_the_previous_text_on_undo() {
    let mut editor = Editor::empty();
    editor.handle(Key::Char('i'));
    for ch in "hello".chars() {
        editor.handle(Key::Char(ch));
    }
    editor.handle(Key::Esc);
    editor.mark_saved();
    editor.handle(Key::Char('i'));
    editor.handle(Key::Char('!'));
    editor.handle(Key::Esc);
    assert!(editor.dirty);
    editor.splice_document("hello!\nlinked");
    assert_eq!(editor.text(), "hello!\nlinked");
    assert!(editor.dirty);
    assert!(editor.cursor() <= editor.text().chars().count());
    editor.handle(Key::Char('u'));
    assert_eq!(editor.text(), "hell!o");
    editor.handle(Key::Ctrl('r'));
    assert_eq!(editor.text(), "hello!\nlinked");
}

#[test]
fn undo_back_to_the_save_clears_the_marker() {
    let mut e = Editor::empty();
    e.handle(Key::Char('i'));
    for ch in "saved".chars() {
        e.handle(Key::Char(ch));
    }
    e.handle(Key::Esc);
    e.mark_saved();
    assert!(!e.dirty);
    e.handle(Key::Char('i'));
    e.handle(Key::Char('X'));
    e.handle(Key::Esc);
    assert!(e.dirty);
    e.handle(Key::Char('u'));
    assert!(!e.dirty, "undo to the save should clear the marker");
    assert_eq!(e.text(), "saved");
    e.handle(Key::Char('u'));
    assert!(e.dirty, "leaving the saved text marks the note");
    assert_ne!(e.text(), "saved");
    e.handle(Key::Ctrl('r'));
    assert!(!e.dirty, "redo back to the save clears the marker");
    assert_eq!(e.text(), "saved");
}
