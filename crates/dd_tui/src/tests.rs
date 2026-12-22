use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use crate::app::{
    App, ConfirmKind, FinderKind, Leader, Modal, Pane, PromptKind, BUSY_POLL, CHANNEL_POLL,
    REST_POLL,
};
use crate::theme::AppTheme;
use crate::toasts::ToastLevel;
use crate::watch::is_watch_content_kind;
use dd_vault_core::{init, FileHit, Paths, Registry, ReindexReport, Vault, VaultEntry};
use notify::event::{AccessKind, AccessMode, DataChange, EventKind, ModifyKind};
use std::time::Duration;

fn send_key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle_event(Event::Key(KeyEvent::new(code, modifiers)))
        .expect("key");
}

fn chrome_app() -> App {
    let mut app = App::new(AppTheme::default());
    app.header_copy = "Files on disk. Opinions in git.".to_string();
    // No Omarchy themes here, so F1 opens the hex editor directly.
    app.omarchy_paths = ldnddev_theme::OmarchyPaths::from_root(std::path::Path::new(
        "/nonexistent/dd_vault_omarchy",
    ));
    app
}

fn buffer_text(app: &mut App, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| crate::draw::draw(frame, app))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        for x in 0..width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn f1_opens_and_closes() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.show_theme);
    assert!(app.theme_editor.is_some());
    assert!(!app.show_help);
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(!app.show_theme);
}

#[test]
fn ctrl_q_quits_while_settings_is_open() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.show_theme);
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(app.should_quit);
}

#[test]
fn bracketed_paste_lands_in_one_step() {
    let mut app = chrome_app();
    app.pane = Pane::Editor;
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    app.handle_event(Event::Paste("ab\r\ncd\u{1b}e[[".into()))
        .expect("paste");
    assert_eq!(app.editor.mode, dd_edit::Mode::Insert);
    assert_eq!(app.editor.text(), "ab\ncde[[");
    assert!(app.modal.is_none());
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(app.editor.text(), "");
}

#[test]
fn paste_into_a_prompt_stays_one_line() {
    let mut app = chrome_app();
    app.modal = Some(Modal::Prompt {
        kind: crate::app::PromptKind::AiModel,
        draft: "m".into(),
        cursor: 1,
    });
    app.paste_text("x\ny\r");
    match app.modal {
        Some(Modal::Prompt { draft, cursor, .. }) => {
            assert_eq!((draft.as_str(), cursor), ("mxy", 3));
        }
        other => panic!("prompt stayed open: {other:?}"),
    }
}

#[test]
fn paste_into_the_tree_filter_stays_one_line() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.tree.filtering);
    app.paste_text("ab\nc");
    assert_eq!(
        (app.tree.filter.as_str(), app.tree.filter_cursor),
        ("abc", 3)
    );
}

#[test]
fn paste_while_help_is_open_does_not_change_the_note() {
    let mut app = chrome_app();
    app.pane = Pane::Editor;
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    app.handle_event(Event::Paste("nope".into()))
        .expect("paste");
    assert_eq!(app.editor.text(), "X");
    assert!(app.show_theme);
}

#[test]
fn f1_lists_omarchy_themes_and_esc_reverts() {
    let dir = tempfile::tempdir().expect("tmp");
    let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ldnddev_theme/tests/fixtures/omarchy/tokyo-night/colors.toml");
    std::fs::create_dir_all(dir.path().join("stock/tokyo-night")).expect("mkdir");
    std::fs::copy(&src, dir.path().join("stock/tokyo-night/colors.toml")).expect("copy");
    std::fs::create_dir_all(dir.path().join("state/theme")).expect("state");
    std::fs::write(dir.path().join("state/theme.name"), "tokyo-night\n").expect("name");
    std::fs::copy(&src, dir.path().join("state/theme/colors.toml")).expect("current");

    let mut app = chrome_app();
    app.omarchy_paths = ldnddev_theme::OmarchyPaths::from_root(dir.path());
    let before = crate::theme::color_to_hex(app.theme.body_background);
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.show_theme);
    assert!(app.theme_picker.is_some());
    assert!(app.theme_editor.is_none());
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        crate::theme::color_to_hex(app.theme.body_background),
        "#1A1B26"
    );
    send_key(&mut app, KeyCode::Char('e'), KeyModifiers::NONE);
    assert!(app.theme_editor.is_some());
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.show_theme);
    assert!(app.theme_editor.is_none());
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.show_theme);
    assert_eq!(
        crate::theme::color_to_hex(app.theme.body_background),
        before
    );
}

#[test]
fn f1_opens_editor_and_esc_closes() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.show_theme);
    assert!(app.theme_editor.is_some());
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.theme_editor.as_ref().unwrap().selected, 1);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.show_theme);
    assert!(app.theme_editor.is_none());
}

#[test]
fn settings_page_scrolls_without_moving_the_row() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    let _ = buffer_text(&mut app, 80, 20);
    let selected = app.theme_editor.as_ref().unwrap().selected;
    send_key(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    assert!(app.help_scroll > 0, "page down should scroll the sheet");
    assert_eq!(app.theme_editor.as_ref().unwrap().selected, selected);
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 70,
        row: 8,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("wheel");
    assert!(app.help_scroll > 10);
    assert_eq!(app.theme_editor.as_ref().unwrap().selected, selected);
}

#[test]
fn ctrl_q_quits_bare_q_does_not() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(!app.should_quit);
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(app.should_quit);
}

#[test]
fn footer_starts_with_f1_help_then_f2_theme() {
    let app = chrome_app();
    let narrow = app.footer_hint(70);
    let wide = app.footer_hint(140);
    assert!(narrow.starts_with("F1:Settings"), "{narrow}");
    assert!(!narrow.contains("F2"), "{narrow}");
    assert!(wide.starts_with("F1: Settings"), "{wide}");
    assert!(!wide.contains("F2"), "{wide}");
}

#[test]
fn footer_follows_pane_mode_and_leader() {
    let mut app = chrome_app();
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  c: Create vault  o: Open vault  AI off  Ctrl+Q: Quit"
    );
    assert_eq!(
        app.footer_hint(70),
        "F1:Settings  c: Create vault  o: Open vault  AI off  ^Q:Quit"
    );

    app.vault = Some(Vault {
        name: "notes".into(),
        root: "/tmp/notes".into(),
        meta_dir: "/tmp/notes/.dd_vault-notes".into(),
    });
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  j/k: Move  Enter: Open  a: New  h/l: Folder  /: Filter  m: Move  AI off  Ctrl+Q: Quit"
    );
    assert_eq!(
        app.footer_hint(60),
        "F1:Settings  j/k: Move  Enter: Open  a: New  ^Q:Quit"
    );

    app.pane = Pane::Editor;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  n: New note  t: Today's note  i: Insert  AI off  Ctrl+Q: Quit"
    );
    app.editor.rel = Some("notes/a.md".into());
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  i: Insert  :w: Save  gf: Follow  AI off  Ctrl+Q: Quit"
    );
    app.editor.mode = dd_edit::Mode::Insert;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  Esc: Normal  Ctrl+S: Save  [[: Link  AI off  Ctrl+Q: Quit"
    );
    app.editor.mode = dd_edit::Mode::Visual;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  y: Yank  d: Delete  Esc: Normal  AI off  Ctrl+Q: Quit"
    );
    app.editor.mode = dd_edit::Mode::Command;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  Enter: Run  Esc: Cancel  AI off  Ctrl+Q: Quit"
    );
    app.editor.mode = dd_edit::Mode::Normal;
    app.pane = Pane::Preview;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  j/k: Scroll  g/G: Ends  Ctrl+click: Open  AI off  Ctrl+Q: Quit"
    );

    app.leader = Leader::Space;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  Space…  p preview  P read  ff files  vv vault  sg search  nd daily  Esc cancel"
    );
    let chord = app.footer_hint(70);
    assert!(chord.starts_with("F1:Settings  Space…"), "{chord}");
    assert!(chord.ends_with("Esc cancel"), "{chord}");
    assert!(chord.chars().count() <= 70, "{chord}");
    assert!(!chord.contains("nd daily"), "{chord}");

    app.leader = Leader::SpaceV;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  Space v…  v: vault picker  Esc: cancel"
    );

    app.leader = Leader::None;
    app.ai.size = crate::ai::AiSize::Chat;
    assert_eq!(
        app.footer_hint(120),
        "F1: Settings  Enter: Send  Esc: Close  Tab: Cycle  Ctrl+Q: Quit"
    );

    app.ai.size = crate::ai::AiSize::Collapsed;
    let drew = app
        .handle_event(Event::Key(KeyEvent::new(
            KeyCode::Char(' '),
            KeyModifiers::NONE,
        )))
        .expect("space");
    assert!(drew, "a pending Space chord must redraw the footer");
    assert_eq!(app.leader, Leader::Space);
}

#[test]
fn tab_and_click_move_focus() {
    let mut app = chrome_app();
    assert_eq!(app.pane, Pane::Tree);
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.pane, Pane::Editor);
    let _ = buffer_text(&mut app, 100, 24);
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.tree_area.x + 1,
        row: app.tree_area.y + 1,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("mouse");
    assert_eq!(app.pane, Pane::Tree);
}

#[test]
fn default_layout_snapshot_wide() {
    let mut app = chrome_app();
    let text = buffer_text(&mut app, 100, 24);
    insta::assert_snapshot!(text);
    assert!(text.contains("dd_vault"));
    assert!(text.contains("no vault"));
    assert!(text.contains("F1: Settings"));
    assert!(!text.contains("F2"));
    assert!(
        text.contains("ORMAL"),
        "the mode stays put; the wide tree covers its first letter"
    );
}

#[test]
fn default_layout_snapshot_narrow() {
    let mut app = chrome_app();
    let text = buffer_text(&mut app, 80, 18);
    insta::assert_snapshot!(text);
    let first_lines: Vec<&str> = text.lines().take(3).collect();
    assert_eq!(first_lines.len(), 3);
    let footer = text.lines().last().unwrap();
    assert!(footer.contains("F1:"), "{footer}");
    assert!(!footer.contains("F2"), "{footer}");
}

#[test]
fn settings_section_shows_only_that_page() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    let colors = buffer_text(&mut app, 100, 24);
    assert!(colors.contains("> Themes"), "{colors}");
    assert!(colors.contains("body_background"), "{colors}");
    assert!(!colors.contains("Open/close"), "{colors}");
    send_key(&mut app, KeyCode::Char(']'), KeyModifiers::NONE);
    let editor = buffer_text(&mut app, 100, 24);
    assert_eq!(app.settings_nav, 1);
    assert!(editor.contains("> Editor"), "{editor}");
    assert!(editor.contains("Wrap lines"), "{editor}");
    assert!(!editor.contains("body_background"), "{editor}");
    assert!(!editor.contains("Open/close"), "{editor}");
    for _ in 0..4 {
        send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    }
    let help = buffer_text(&mut app, 100, 24);
    assert_eq!(app.settings_nav, 5);
    assert!(help.contains("> Help"), "{help}");
    assert!(help.contains("Open/close"), "{help}");
    assert!(!help.contains("body_background"), "{help}");
    assert!(app.settings_nav_area.height > 1, "nav was not drawn");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.settings_nav_area.x,
        row: app.settings_nav_area.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("nav click");
    let back = buffer_text(&mut app, 100, 24);
    assert_eq!(app.settings_nav, 0);
    assert!(back.contains("> Themes"), "{back}");
    assert!(back.contains("body_background"), "{back}");
    assert!(!back.contains("Open/close"), "{back}");
}

#[test]
fn settings_tab_moves_sections_and_runs_rows() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert_eq!(
        app.theme_editor
            .as_ref()
            .map(|editor| editor.save_target.label()),
        Some("global")
    );
    send_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert_eq!(
        app.theme_editor
            .as_ref()
            .map(|editor| editor.save_target.label()),
        Some("local")
    );
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app
        .theme_editor
        .as_ref()
        .is_some_and(|editor| editor.editing_hex));
    send_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert_eq!(
        app.theme_editor
            .as_ref()
            .map(|editor| editor.save_target.label()),
        Some("local"),
        "t edits the hex field and leaves the save target"
    );
    assert_eq!(app.settings_nav, 0);
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.settings_nav, 1);
    send_key(&mut app, KeyCode::BackTab, KeyModifiers::NONE);
    assert_eq!(app.settings_nav, 0);
    send_key(&mut app, KeyCode::Tab, KeyModifiers::SHIFT);
    assert_eq!(app.settings_nav, 0, "Shift-Tab stops on the first section");
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert!(app.wrap_notes);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.wrap_notes);
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    let window = buffer_text(&mut app, 100, 24);
    assert!(window.contains("Show preview"), "{window}");
    assert!(window.contains("Zen"), "{window}");
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    let ai = buffer_text(&mut app, 120, 30);
    assert_eq!(app.settings_nav, 3);
    assert!(ai.contains("Enabled"), "{ai}");
    assert!(ai.contains("SpaceXAI"), "{ai}");
    assert!(ai.contains("Provider"), "{ai}");
    for _ in 0..7 {
        send_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let draft = match &app.modal {
        Some(Modal::Prompt {
            kind: PromptKind::AiModel,
            draft,
            ..
        }) => draft.clone(),
        other => panic!("model prompt, got {other:?}"),
    };
    assert!(app.show_theme);
    send_key(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Prompt {
            kind: PromptKind::AiModel,
            draft: next,
            ..
        }) => assert_eq!(next, &format!("{draft}z")),
        other => panic!("prompt kept the key, got {other:?}"),
    }
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(app.show_theme);
    for _ in 0..3 {
        send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    }
    assert_eq!(app.settings_nav, 5);
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.settings_nav, 5, "Tab stops on Help");
}

#[test]
fn f1_help_snapshot() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 100, 24);
    insta::assert_snapshot!(text);
    assert!(text.contains("Settings"));
    assert!(text.contains("body_background") || text.contains("background"));
}

#[test]
fn toast_snapshot() {
    let mut app = chrome_app();
    app.push_toast(ToastLevel::Info, "vault ready");
    app.push_toast(ToastLevel::Warning, "theme skipped");
    let text = buffer_text(&mut app, 100, 24);
    insta::assert_snapshot!(text);
    assert!(text.contains("theme skipped"));
}

#[test]
fn header_and_footer_heights_are_fixed() {
    let mut app = chrome_app();
    let text = buffer_text(&mut app, 90, 20);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 20);
    assert!(lines[0].contains("dd_vault"));
    assert!(lines[19].contains("F1:"));
}

#[test]
fn open_vault_updates_header() {
    let mut app = chrome_app();
    app.vault = Some(Vault {
        name: "notes".into(),
        root: "/tmp/notes".into(),
        meta_dir: "/tmp/notes/.dd_vault-notes".into(),
    });
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("vault:notes"), "{text}");
    assert!(!text.contains("no vault"), "{text}");
}

#[test]
fn space_vv_opens_picker() {
    let mut app = chrome_app();
    app.registry.vaults.push(VaultEntry {
        name: "alpha".into(),
        path: "/tmp/alpha".into(),
    });
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(app.leader, Leader::Space);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    assert_eq!(app.leader, Leader::SpaceV);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::VaultPicker { selected: 0 })
    ));
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("Open vault"), "{text}");
    assert!(text.contains("alpha"), "{text}");
}

#[test]
fn space_vv_opens_picker_from_editor_and_preview() {
    let mut app = chrome_app();
    app.registry.vaults.push(VaultEntry {
        name: "alpha".into(),
        path: "/tmp/alpha".into(),
    });
    app.pane = Pane::Editor;
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(matches!(app.modal, Some(Modal::VaultPicker { .. })));
    app.modal = None;
    app.leader = Leader::None;
    app.pane = Pane::Preview;
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(matches!(app.modal, Some(Modal::VaultPicker { .. })));
}

#[test]
fn picker_d_unregisters_vault_keeps_folder() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("keep-me");
    let vault = init(&root).expect("init");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    app.open_picker();
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::ForgetVault { .. },
            ..
        })
    ));
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.registry.vaults.is_empty());
    assert!(app.vault.is_none());
    assert!(root.is_dir(), "folder must remain");
}

#[test]
fn picker_enter_opens_real_vault() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("work");
    let vault = init(&root).expect("init");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.registry.register(&vault);
    app.open_picker();
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.vault.as_ref().map(|v| v.name.as_str()), Some("work"));
    assert!(app.modal.is_none());
    let saved = Registry::load(app.paths.as_ref().unwrap()).expect("registry");
    assert_eq!(saved.last_path(), Some(vault.root.clone()));
}

#[test]
fn apply_initial_vault_uses_last_path() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("daily");
    let vault = init(&root).expect("init");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.registry.register(&vault);
    app.apply_initial_vault(None);
    assert_eq!(app.vault.as_ref().map(|v| v.name.as_str()), Some("daily"));
}

fn vault_app() -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("notes");
    let vault = init(&root).expect("init");
    std::fs::write(root.join("notes/hello.md"), "# hi\n").expect("note");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    (dir, app)
}

#[test]
fn tree_lists_vault_dirs_hides_gitignore() {
    let (_dir, mut app) = vault_app();
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("notes/"), "{text}");
    assert!(text.contains("assets/"), "{text}");
    assert!(
        !text.contains(".gitignore"),
        "tree should hide .gitignore: {text}"
    );
}

#[test]
fn rename_caret_moves_with_arrows_and_a_click() {
    let (_dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    app.tree.enter();
    let hello = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "hello.md")
        .expect("hello");
    app.tree.selected = hello;
    send_key(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Prompt { draft, cursor, .. }) => {
            assert_eq!(draft, "hello.mXd");
            assert_eq!(*cursor, "hello.mX".chars().count());
        }
        other => panic!("rename prompt missing: {other:?}"),
    }
    let _ = buffer_text(&mut app, 100, 30);
    assert!(app.modal_line.area.width > 0, "rename field was not drawn");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.modal_line.area.x,
        row: app.modal_line.area.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("click");
    send_key(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Prompt { draft, cursor, .. }) => {
            assert_eq!(draft, "Zhello.mXd");
            assert_eq!(*cursor, 1);
        }
        other => panic!("rename prompt missing: {other:?}"),
    }
}

#[test]
fn hex_click_places_the_caret() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.theme_editor.is_some());
    let _ = buffer_text(&mut app, 120, 40);
    assert!(app.hex_line.area.width > 5, "hex field was not drawn");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.hex_line.area.x + app.hex_line.prefix,
        row: app.hex_line.area.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("click");
    let editor = app.theme_editor.as_ref().expect("editor");
    assert!(editor.editing_hex);
    assert_eq!(editor.hex_cursor, 0);
}

#[test]
fn move_rewrites_a_relative_link_and_undoes_both() {
    let (dir, mut app) = vault_app();
    let root = dir.path().join("notes");
    std::fs::write(root.join("notes/log.md"), "[hi](hello.md)\n").expect("log");
    app.reload_tree();
    app.pane = Pane::Tree;
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    send_key(&mut app, KeyCode::Char('m'), KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("Move one file")),
        "{:?}",
        app.toasts
    );

    let hello = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "hello.md")
        .expect("hello");
    app.tree.selected = hello;
    send_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('m'), KeyModifiers::NONE);
    assert!(app.tree.filtering);
    assert!(app.tree.filter.contains('m'));
    assert!(app.modal.is_none());
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.tree.filtering);

    send_key(&mut app, KeyCode::Char('m'), KeyModifiers::NONE);
    assert!(matches!(app.modal, Some(Modal::MoveTo { .. })));
    for ch in "assets".chars() {
        send_key(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        matches!(
            app.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::MoveReady { .. },
                ..
            })
        ),
        "{:?}",
        app.modal
    );
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(root.join("notes/hello.md").is_file());
    assert!(!root.join("assets/hello.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("notes/log.md")).expect("log"),
        "[hi](hello.md)\n"
    );

    send_key(&mut app, KeyCode::Char('m'), KeyModifiers::NONE);
    for ch in "assets".chars() {
        send_key(&mut app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(root.join("assets/hello.md").is_file());
    assert!(!root.join("notes/hello.md").exists());
    let log = std::fs::read_to_string(root.join("notes/log.md")).expect("log");
    assert!(log.contains("../assets/hello.md"), "{log}");
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("Undo move")),
        "{:?}",
        app.toasts
    );
    assert!(app.undo_move.is_some());
    app.undo_last_move();
    assert!(root.join("notes/hello.md").is_file());
    assert!(!root.join("assets/hello.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("notes/log.md")).expect("log"),
        "[hi](hello.md)\n"
    );
}

#[test]
fn tree_opens_at_vault_root() {
    let (_dir, app) = vault_app();
    let names: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(names.iter().any(|n| n == "notes"), "{names:?}");
    assert!(names.iter().any(|n| n == "notes/"), "{names:?}");
    assert!(names.iter().any(|n| n == "assets/"), "{names:?}");
    assert!(names.iter().any(|n| n == "hello.md"), "{names:?}");
    assert!(names.iter().any(|n| n == "daily/"), "{names:?}");
    assert!(!names.iter().any(|n| n == ".."), "{names:?}");
    assert!(app.tree.expanded.contains(std::path::Path::new("notes")));
    assert!(!app.tree.expanded.contains(std::path::Path::new("assets")));
}

#[test]
fn tree_reload_stays_in_the_open_folder() {
    let (dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    let root = dir.path().join("notes");
    std::fs::create_dir_all(root.join("notes/archive/old")).unwrap();
    std::fs::write(root.join("notes/archive/old/x.md"), "x\n").unwrap();
    app.reload_tree();
    let names: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(app.tree.expanded.contains(std::path::Path::new("notes")));
    assert!(names.iter().any(|n| n == "hello.md"), "{names:?}");
    assert!(names.iter().any(|n| n == "assets/"), "{names:?}");
    assert!(
        names.iter().any(|n| n == "archive/"),
        "a new sibling appears in the open folder: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "old/" || n == "x.md"),
        "children of the new folder stay collapsed: {names:?}"
    );
}

#[test]
fn tree_jk_and_enter_opens_file() {
    let (_dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    let hello = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "hello.md")
        .expect("hello");
    app.tree.selected = hello;
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert_eq!(app.pane, Pane::Editor);
}

#[test]
fn tree_hl_enters_and_leaves() {
    let (_dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    send_key(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    let visible: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(!visible.iter().any(|n| n == "hello.md"), "{visible:?}");
    assert!(visible.iter().any(|n| n == "assets/"), "{visible:?}");
    send_key(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    let visible: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(visible.iter().any(|n| n == "hello.md"), "{visible:?}");
    assert!(visible.iter().any(|n| n == "assets/"), "{visible:?}");
    assert!(!visible.iter().any(|n| n == ".."), "{visible:?}");
    send_key(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
    assert_ne!(
        app.tree.selected_rel(),
        Some(std::path::PathBuf::from("notes"))
    );
    send_key(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(
        app.tree.selected_rel(),
        Some(std::path::PathBuf::from("notes"))
    );
}

#[test]
fn tree_new_file_and_delete() {
    let (_dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    send_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    assert!(matches!(app.modal, Some(Modal::Prompt { .. })));
    for c in ['s', 'p', 'a', 'r', 'k'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    let root = app.vault.as_ref().unwrap().root.clone();
    assert!(root.join("notes/spark.md").is_file());
    assert_eq!(app.editor.rel.as_deref(), Some("notes/spark.md"));

    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    if app.pane == Pane::Preview {
        send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    }
    assert_eq!(app.pane, Pane::Tree);
    let idx = app
        .tree
        .visible()
        .iter()
        .position(|r| r.rel.ends_with("spark.md"))
        .expect("spark");
    app.tree.selected = idx;
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert!(!root.join("notes/spark.md").exists());
    assert!(app.editor.rel.is_none());
}

#[test]
fn tree_filter_narrows_rows() {
    let (_dir, mut app) = vault_app();
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    send_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(app.tree.filtering);
    for c in ['h', 'e', 'l', 'l', 'o'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    let rows = app.tree.visible();
    let names: Vec<_> = rows.iter().map(|r| r.name.clone()).collect();
    assert!(names.iter().any(|n| n == "hello.md"), "{names:?}");
    assert!(rows.iter().any(|r| r.hint == "notes/"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("assets")), "{names:?}");
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.tree.filtering);
    assert!(app.tree.filter.is_empty());
    assert_eq!(
        app.tree.selected_rel(),
        Some(std::path::PathBuf::from("notes"))
    );
    let names: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(names.iter().any(|n| n == "assets/"), "{names:?}");
    assert!(names.iter().any(|n| n == "hello.md"), "{names:?}");
}

#[test]
fn tree_filter_arrows_move_the_row_and_enter_opens_it() {
    let (_dir, mut app) = vault_app();
    send_key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    for c in ['n', 'o', 't', 'e', 's'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    assert_eq!(app.tree.filter_cursor, 5);
    let before = app.tree.selected;
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.tree.filter_cursor, 5);
    assert!(app.tree.selected > before);
    send_key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    let hello = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "hello.md")
        .expect("hello");
    app.tree.selected = hello;
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert_eq!(app.pane, Pane::Editor);
    assert!(app.tree.filter.is_empty());
    let names: Vec<_> = app
        .tree
        .visible()
        .iter()
        .map(|row| row.name.clone())
        .collect();
    assert!(names.iter().any(|name| name == "assets/"), "{names:?}");
    assert!(names.iter().any(|name| name == "hello.md"), "{names:?}");
}

#[test]
fn load_note_rejects_paths_outside_the_vault() {
    let (dir, mut app) = vault_app();
    let outside = dir.path().join("secret.md");
    std::fs::write(&outside, "SECRET\n").unwrap();
    app.load_note(std::path::PathBuf::from("../secret.md"));
    assert!(!app.editor.text().contains("SECRET"));
    assert_ne!(app.editor.rel.as_deref(), Some("../secret.md"));
    assert!(
        app.toasts
            .iter()
            .any(|t| t.message.contains("invalid") || t.message.contains("escapes")),
        "{:?}",
        app.toasts
            .iter()
            .map(|t| t.message.clone())
            .collect::<Vec<_>>()
    );

    #[cfg(unix)]
    {
        let root = app.vault.as_ref().unwrap().root.clone();
        std::os::unix::fs::symlink(&outside, root.join("notes/leak.md")).unwrap();
        app.toasts.clear();
        app.load_note(std::path::PathBuf::from("notes/leak.md"));
        assert!(!app.editor.text().contains("SECRET"));
        assert!(
            app.toasts.iter().any(|t| t.message.contains("escapes")),
            "{:?}",
            app.toasts
                .iter()
                .map(|t| t.message.clone())
                .collect::<Vec<_>>()
        );
        std::fs::write(outside, "STILL\n").unwrap();
        let err = dd_vault_core::write_vault_file(
            &root,
            std::path::Path::new("notes/leak.md"),
            b"pwned\n",
        );
        assert!(err.is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("secret.md")).unwrap(),
            "STILL\n"
        );
    }
}

#[test]
fn editor_opens_and_edits_file() {
    let (dir, mut app) = vault_app();
    let _ = dir;
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert!(!app.editor.dirty);
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("hi") || text.contains("# hi"), "{text}");
    assert!(text.contains("NORMAL"), "{text}");
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('!'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.editor.dirty);
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!app.editor.dirty);
    let body = std::fs::read_to_string(app.editor.path.as_ref().unwrap()).expect("read");
    assert!(body.contains('!'), "{body}");
}

#[test]
fn preview_renders_and_toggles() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("notes");
    let vault = init(&root).expect("init");
    std::fs::write(
        root.join("notes/hello.md"),
        "# UniqueHeading\n\nSee [[Inbox]] and a task:\n- [x] done\n",
    )
    .expect("note");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    assert!(app.preview_visible);
    let text = buffer_text(&mut app, 120, 28);
    assert!(text.contains("preview"), "{text}");
    assert!(text.contains("UniqueHeading"), "{text}");
    assert!(text.contains("Inbox") || text.contains("done"), "{text}");

    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('p'), KeyModifiers::NONE);
    assert!(!app.preview_visible);
    let _ = buffer_text(&mut app, 120, 28);
    assert_eq!(app.preview_area.height, 0);
}

#[test]
fn insert_arrows_move_in_tui() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.editor.mode, dd_edit::Mode::Insert);
    let before = app.editor.cursor_line_col();
    send_key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    let after = app.editor.cursor_line_col();
    assert_ne!(before, after, "arrows should move in INSERT");
}

#[test]
fn content_search_opens_at_the_match_and_jump_returns() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("notes");
    let vault = init(&root).expect("init");
    let mut body = String::new();
    for i in 0..40 {
        body.push_str(&format!("line {i} filler words stay put\n"));
    }
    body.push_str("NeedleWord sits here\n");
    std::fs::write(root.join("notes/long.md"), format!("# Long\n\n{body}")).expect("write");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    let start = std::time::Instant::now();
    while app.index_rx.is_some() && start.elapsed().as_secs() < 3 {
        app.poll_index();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    app.load_note(std::path::PathBuf::from("notes/long.md"));
    let start_cursor = app.editor.cursor();
    app.open_finder(FinderKind::Content);
    for c in "NeedleWord".chars() {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        app.editor.cursor() > start_cursor + 40,
        "caret {}",
        app.editor.cursor()
    );
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("NeedleWord"), "{text}");
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert_eq!(app.editor.cursor(), start_cursor);
}

#[test]
fn settings_at_60_by_16_keeps_save_and_revert() {
    let mut app = chrome_app();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 60, 16);
    assert!(text.contains("Save"), "{text}");
    assert!(text.contains("Revert"), "{text}");
    assert_eq!(crate::draw::settings_sheet_width(60), 60);
    assert_eq!(crate::draw::settings_sheet_width(100), 50);
}

#[test]
fn file_finder_opens_note() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("notes");
    let vault = init(&root).expect("init");
    std::fs::write(root.join("notes/hello.md"), "# Hello\nUniqueFTSToken\n").expect("write");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    let start = std::time::Instant::now();
    while app.index_rx.is_some() && start.elapsed().as_secs() < 3 {
        app.poll_index();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    app.open_finder(FinderKind::Files);
    assert!(matches!(app.modal, Some(Modal::Finder { .. })));
    for c in ['h', 'e', 'l'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        app.editor
            .rel
            .as_deref()
            .is_some_and(|r| r.contains("hello")),
        "{:?}",
        app.editor.rel
    );
}

#[test]
fn watch_reloads_clean_buffer() {
    let (dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let abs = dir.path().join("notes/notes/hello.md");
    std::fs::write(&abs, "# external\n").expect("write");
    app.handle_fs_changes(&[abs]);
    assert!(!app.editor.dirty);
    assert!(
        app.editor.text().contains("external"),
        "{}",
        app.editor.text()
    );
    assert!(app.modal.is_none());
}

#[test]
fn watch_prompts_when_dirty() {
    let (dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.editor.dirty);
    let abs = dir.path().join("notes/notes/hello.md");
    std::fs::write(&abs, "# disk\n").expect("write");
    app.handle_fs_changes(&[abs]);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::ReloadDisk { .. },
            ..
        })
    ));
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(!app.editor.dirty);
    assert!(app.editor.text().contains("disk"), "{}", app.editor.text());
}

fn git_init_at(root: &std::path::Path) {
    use std::process::Command;
    assert!(Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(root)
        .status()
        .unwrap()
        .success());
    for (k, v) in [
        ("user.email", "vault-test@example.com"),
        ("user.name", "dd_vault test"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        assert!(Command::new("git")
            .args(["config", k, v])
            .current_dir(root)
            .status()
            .unwrap()
            .success());
    }
}

fn type_cmd(app: &mut App, cmd: &str) {
    send_key(app, KeyCode::Char(':'), KeyModifiers::NONE);
    for c in cmd.chars() {
        send_key(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(app, KeyCode::Enter, KeyModifiers::NONE);
}

#[test]
fn a_long_title_keeps_the_mode_and_the_unsaved_mark() {
    let (_dir, mut app) = vault_app();
    app.editor.rel = Some("notes/very/deep/folder/and/another/plan.md".into());
    app.editor.dirty = true;
    let title = app.editor_title_in(28);
    assert!(title.contains("NORMAL"), "{title}");
    assert!(title.contains('±'), "{title}");
    assert!(title.contains('…'), "{title}");
    assert_eq!(
        app.editor_title(),
        " notes/very/deep/folder/and/another/plan.md — NORMAL ± "
    );
}

#[test]
fn editor_title_shows_git_badge() {
    let (_dir, mut app) = vault_app();
    assert!(
        !app.editor_title().contains("git:"),
        "{}",
        app.editor_title()
    );
    let root = app.vault.as_ref().unwrap().root.clone();
    git_init_at(&root);
    app.refresh_git();
    let title = app.editor_title();
    assert!(title.contains("git:±"), "{title}");

    let extra: Vec<String> = Vec::new();
    let ctx = dd_vault_core::GitCtx {
        root: &root,
        credentials: None,
        extra_secret_patterns: &extra,
    };
    dd_vault_core::commit(&ctx, "init").expect("commit");
    app.refresh_git();
    let title = app.editor_title();
    assert!(title.contains("git:clean"), "{title}");

    std::fs::write(root.join("notes/hello.md"), "# hi\nchanged\n").unwrap();
    app.refresh_git();
    let title = app.editor_title();
    assert!(title.contains("git:±"), "{title}");
}

#[test]
fn git_commit_modal_and_secret_scan() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    git_init_at(&root);
    app.refresh_git();
    app.pane = Pane::Editor;

    type_cmd(&mut app, "git commit");
    assert!(matches!(
        app.modal,
        Some(Modal::Prompt {
            kind: crate::app::PromptKind::GitCommit { .. },
            ..
        })
    ));
    for c in ['i', 'n', 'i', 't'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    let start = std::time::Instant::now();
    while app.git_rx.is_some() && start.elapsed().as_secs() < 3 {
        app.poll_git();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.poll_git();
    assert!(
        app.editor_title().contains("git:clean"),
        "{}",
        app.editor_title()
    );

    std::fs::write(root.join("notes/hello.md"), "leak ghp_ABCDEF\n").unwrap();
    app.refresh_git();
    type_cmd(&mut app, "git commit");
    for c in ['b', 'a', 'd'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let start = std::time::Instant::now();
    while app.git_rx.is_some() && start.elapsed().as_secs() < 3 {
        app.poll_git();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.poll_git();
    assert!(
        app.toasts
            .iter()
            .any(|t| t.message.contains("secret") || t.message.contains("ghp_")),
        "{:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
}

#[test]
fn busy_header_shows_dd_loader() {
    let mut app = chrome_app();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.git_rx = Some(rx);
    app.busy_kind = Some("pushing");
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("d_d"), "family loader missing: {text}");
    assert!(text.contains("pushing") || text.contains("d_d"), "{text}");
}

#[test]
fn git_push_when_dirty_prompts_commit() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    git_init_at(&root);
    app.refresh_git();
    app.pane = Pane::Editor;
    type_cmd(&mut app, "git push");
    assert!(
        matches!(
            app.modal,
            Some(Modal::Prompt {
                kind: crate::app::PromptKind::GitCommit { then_push: true },
                ..
            })
        ),
        "{:?}",
        app.modal
    );
}

#[test]
fn git_status_command_toasts() {
    let (_dir, mut app) = vault_app();
    app.pane = Pane::Editor;
    type_cmd(&mut app, "git");
    assert!(
        app.toasts
            .iter()
            .any(|t| t.message.contains("Not a git repository")),
        "{:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
}

#[test]
fn git_conflict_notice_dismisses() {
    let mut app = chrome_app();
    app.modal = Some(Modal::Notice {
        title: " Git conflicts ".into(),
        message: "notes/a.conflict-1.md".into(),
    });
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
}

#[test]
fn editor_click_places_caret() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let _ = buffer_text(&mut app, 100, 24);
    let inner = app.editor_inner;
    let gutter = app.editor.gutter_cols();
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + gutter + 1,
        row: inner.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("click");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: inner.x + gutter + 1,
        row: inner.y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("up");
    assert_eq!(app.pane, Pane::Editor);
    assert_eq!(app.editor.mode, dd_edit::Mode::Normal);
    let (_line, col) = app.editor.cursor_line_col();
    assert_eq!(col, 1);
}

#[test]
fn editor_drag_selects_visual() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let _ = buffer_text(&mut app, 100, 24);
    let inner = app.editor_inner;
    let gutter = app.editor.gutter_cols();
    let y = inner.y;
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + gutter,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("down");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: inner.x + gutter + 3,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("drag");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: inner.x + gutter + 3,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("up");
    assert_eq!(app.editor.mode, dd_edit::Mode::Visual);
    assert!(app.editor.visual_highlight().is_some());
}

#[test]
fn palette_opens_on_space_space() {
    let (_dir, mut app) = vault_app();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert!(matches!(app.modal, Some(Modal::Palette { .. })));
    for c in ['d', 'a', 'i', 'l', 'y'] {
        send_key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        matches!(app.modal, Some(Modal::Confirm { .. })),
        "daily from the palette names the file before creating it"
    );
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(
        app.editor
            .rel
            .as_deref()
            .is_some_and(|r| r.contains("daily") && r.ends_with(".md")),
        "{:?}",
        app.editor.rel
    );
}

#[test]
fn space_nd_opens_daily() {
    let (_dir, mut app) = vault_app();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Confirm { message, .. }) => {
            assert!(message.contains("notes/daily/"), "{message}");
            assert!(message.contains(".md"), "{message}");
        }
        other => panic!("daily should confirm before creating, got {other:?}"),
    }
    let root = app.vault.as_ref().unwrap().root.clone();
    assert!(
        !root.join("notes/daily").read_dir().unwrap().any(|ent| {
            ent.ok()
                .and_then(|ent| ent.path().extension().map(|ext| ext == "md"))
                .unwrap_or(false)
        }),
        "daily file must not exist before confirm"
    );
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    let rel = app.editor.rel.clone().expect("daily");
    assert!(rel.contains("daily"), "{rel}");
    assert!(rel.ends_with(".md"), "{rel}");
    let abs = app.vault.as_ref().unwrap().root.join(&rel);
    assert!(abs.is_file(), "{}", abs.display());
}

#[test]
fn ai_card_collapsed_in_layout() {
    let mut app = chrome_app();
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("AI"), "{text}");
    assert!(text.contains("off"), "{text}");
}

#[test]
fn space_ai_expands_card() {
    let (_dir, mut app) = vault_app();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('a'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    assert_eq!(app.ai.size, crate::ai::AiSize::Chat);
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("AI"), "{text}");
}

#[test]
fn ai_off_refuses_request() {
    let (_dir, mut app) = vault_app();
    app.request_ai("hello".into(), None);
    assert!(
        app.toasts.iter().any(|t| t.message.contains("AI is off")),
        "{:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
    assert!(app.modal.is_none());
}

#[test]
fn ai_scripted_consent_inserts() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    app.ai.scripted = Some(vec!["UNIQUEAIOUT".into()]);
    app.request_ai("say hi".into(), None);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::AiSend,
            ..
        })
    ));
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    let start = std::time::Instant::now();
    while app.ai.rx.is_some() && start.elapsed().as_secs() < 2 {
        app.poll_ai();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.poll_ai();
    assert!(
        app.editor.text().contains("UNIQUEAIOUT"),
        "{}",
        app.editor.text()
    );
}

#[test]
fn reselecting_the_open_vault_keeps_the_draft() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let draft = app.editor.text();
    let cursor = app.editor.cursor();
    app.open_picker();
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(app.editor.dirty);
    assert_eq!(app.editor.text(), draft);
    assert_eq!(app.editor.cursor(), cursor);
    assert_eq!(
        app.vault.as_ref().map(|vault| vault.name.as_str()),
        Some("notes")
    );
}

#[test]
fn switching_or_quitting_asks_before_dropping_a_draft() {
    let dir = tempfile::tempdir().expect("tmp");
    let first = init(&dir.path().join("notes")).expect("init");
    let second = init(&dir.path().join("other")).expect("init");
    std::fs::write(first.root.join("notes/hello.md"), "# hi\n").expect("note");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(first);
    app.registry.register(&second);
    app.toasts.clear();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let draft = app.editor.text();
    app.open_picker();
    send_key(&mut app, KeyCode::Char('G'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        matches!(
            app.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::Leave { .. },
                ..
            })
        ),
        "{:?}",
        app.modal
    );
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("save and continue"), "{text}");
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert_eq!(app.editor.text(), draft);
    assert_eq!(
        app.vault.as_ref().map(|vault| vault.name.as_str()),
        Some("notes")
    );
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(!app.should_quit);
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    assert!(app.should_quit);
}

#[test]
fn forgetting_an_unrelated_vault_leaves_the_editor() {
    let dir = tempfile::tempdir().expect("tmp");
    let first = init(&dir.path().join("notes")).expect("init");
    let second = init(&dir.path().join("other")).expect("init");
    std::fs::write(first.root.join("notes/hello.md"), "# hi\n").expect("note");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(first);
    app.registry.register(&second.clone());
    app.toasts.clear();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.open_picker();
    send_key(&mut app, KeyCode::Char('G'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.editor.dirty);
    assert!(app.editor.text().contains('Q'));
    assert_eq!(
        app.vault.as_ref().map(|vault| vault.name.as_str()),
        Some("notes")
    );
    assert!(second.root.is_dir());
    assert!(app
        .registry
        .vaults
        .iter()
        .all(|entry| entry.name != "other"));
}

#[test]
fn forgetting_the_open_vault_waits_for_the_draft() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.open_picker();
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::Leave { .. },
            ..
        })
    ));
    assert!(app.vault.is_some());
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.editor.dirty);
    assert!(app.vault.is_some());
    assert_eq!(app.registry.vaults.len(), 1);
}

#[test]
fn short_terminal_hides_preview_without_panic() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.preview_visible = true;
    app.preview_split = 9;
    app.pane = Pane::Preview;
    let draft = app.editor.text();
    for height in [15u16, 14, 13] {
        let _ = buffer_text(&mut app, 80, height);
        assert!(app.preview_visible, "height {height}");
        assert_eq!(app.editor.text(), draft);
        if height <= 14 {
            assert_eq!(app.preview_area.height, 0, "height {height}");
            assert_eq!(app.pane, Pane::Editor, "height {height}");
        }
    }
    assert_eq!(app.preview_area.height, 0);
    assert_eq!(app.preview_split, 9);
    let _ = buffer_text(&mut app, 80, 24);
    assert!(
        app.preview_area.height > 0,
        "preview returns when the terminal grows"
    );
    assert_eq!(app.editor.text(), draft);
}

#[test]
fn kept_disk_version_does_not_hide_the_next_change() {
    let (dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let abs = dir.path().join("notes/notes/hello.md");
    std::fs::write(&abs, "# one\n").expect("write");
    app.handle_fs_changes(std::slice::from_ref(&abs));
    send_key(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(app.editor.text().contains('Q'));
    std::fs::write(&abs, "# two\n").expect("write");
    app.handle_fs_changes(std::slice::from_ref(&abs));
    assert!(
        matches!(
            app.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::ReloadDisk { .. },
                ..
            })
        ),
        "a later disk revision must ask again"
    );
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    std::fs::remove_file(&abs).expect("remove");
    std::fs::write(&abs, "# recreated\n").expect("write");
    app.handle_fs_changes(&[abs]);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::ReloadDisk { .. },
            ..
        })
    ));
}

#[test]
fn save_refuses_an_unseen_external_revision() {
    let (dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(app.modal.is_none(), "a normal save must not ask");
    let abs = dir.path().join("notes/notes/hello.md");
    assert!(std::fs::read_to_string(&abs).unwrap().contains('Q'));
    std::fs::write(&abs, "# from outside\n").expect("write");
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::DiskConflict { .. },
            ..
        })
    ));
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# from outside\n");
    assert!(app.editor.text().contains('Z'));
    let shown = buffer_text(&mut app, 100, 24);
    assert!(shown.contains("save a copy"), "{shown}");
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    assert!(dir.path().join("notes/notes/hello.copy.md").is_file());
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# from outside\n");
}

#[test]
fn an_unchanged_note_can_undo_an_ai_insert() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let before = app.editor.text();
    app.ai.scripted = Some(vec!["UNIQUEAIOUT".into()]);
    app.request_ai("say hi".into(), None);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    let start = std::time::Instant::now();
    while app.ai.rx.is_some() && start.elapsed().as_secs() < 2 {
        app.poll_ai();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.poll_ai();
    assert!(app.editor.text().contains("UNIQUEAIOUT"));
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.pane = Pane::Editor;
    send_key(&mut app, KeyCode::Char('u'), KeyModifiers::NONE);
    assert_eq!(app.editor.text(), before);
}

#[test]
fn a_delayed_ai_reply_stays_with_the_original_note() {
    let (dir, mut app) = vault_app();
    let root = dir.path().join("notes");
    std::fs::write(root.join("notes/two.md"), "# two\n").expect("two");
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    app.ai.scripted = Some(vec!["UNIQUEAIOUT".into()]);
    app.request_ai("say hi".into(), None);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    app.load_note(std::path::PathBuf::from("notes/two.md"));
    let start = std::time::Instant::now();
    while app.ai.rx.is_some() && start.elapsed().as_secs() < 2 {
        app.poll_ai();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.poll_ai();
    assert!(
        !app.editor.text().contains("UNIQUEAIOUT"),
        "{}",
        app.editor.text()
    );
    assert_eq!(app.editor.rel.as_deref(), Some("notes/two.md"));
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::AiReview,
            ..
        })
    ));
    let shown = buffer_text(&mut app, 100, 24);
    assert!(shown.contains("open original"), "{shown}");
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert!(!app.editor.text().contains("UNIQUEAIOUT"));
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.ai.held.is_none());
    assert!(app.modal.is_none());
}

#[test]
fn a_failed_save_keeps_the_file_and_offers_retry() {
    let (dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    dd_vault_core::fail_next_replace();
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::SaveFailed { .. },
            ..
        })
    ));
    let abs = dir.path().join("notes/notes/hello.md");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# hi\n");
    assert!(app.editor.dirty);
    assert!(app.editor.text().contains('Z'));
    let shown = buffer_text(&mut app, 80, 24);
    assert!(shown.contains("retry"), "{shown}");
    assert!(shown.contains("save a copy"), "{shown}");
    send_key(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(!app.editor.dirty);
    assert!(std::fs::read_to_string(&abs).unwrap().contains('Z'));
}

#[test]
fn discard_does_not_clear_a_note_when_the_destination_is_missing() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.navigate(crate::app::NavigateTo::file(std::path::PathBuf::from(
        "notes/missing.md",
    )));
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::Discard { .. },
            ..
        })
    ));
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert!(app.editor.dirty);
    assert!(app.editor.text().contains('Q'));
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(!app.should_quit);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::Leave { .. },
            ..
        })
    ));
}

#[test]
fn delete_moves_a_folder_to_trash_and_ignores_enter() {
    let (dir, mut app) = vault_app();
    let root = dir.path().join("notes");
    std::fs::create_dir_all(root.join("notes/projects")).unwrap();
    std::fs::write(root.join("notes/projects/Plan.md"), "# plan\n").unwrap();
    app.reload_tree();
    app.load_note(std::path::PathBuf::from("notes/projects/Plan.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let notes = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "notes/")
        .expect("notes");
    app.tree.selected = notes;
    app.tree.enter();
    let folder = app
        .tree
        .visible()
        .iter()
        .position(|row| row.name == "projects/")
        .expect("projects");
    app.tree.selected = folder;
    app.pane = Pane::Tree;
    send_key(&mut app, KeyCode::Char('d'), KeyModifiers::NONE);
    let shown = buffer_text(&mut app, 80, 24);
    assert!(shown.contains("trash"), "{shown}");
    assert!(shown.contains("1 item"), "{shown}");
    assert!(shown.contains("Unsaved"), "{shown}");
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(root.join("notes/projects/Plan.md").is_file());
    send_key(&mut app, KeyCode::Char('t'), KeyModifiers::NONE);
    assert!(!root.join("notes/projects").exists());
    assert!(app.editor.rel.is_none());
    let meta = app.vault.as_ref().unwrap().meta_dir.clone();
    let trashed = meta.join("trash");
    assert!(trashed.is_dir());
    let bucket = std::fs::read_dir(&trashed)
        .unwrap()
        .flatten()
        .next()
        .expect("bucket")
        .path();
    let report = dd_vault_core::restore_trash(&root, &bucket).unwrap();
    assert!(report.restored >= 1);
    assert_eq!(
        std::fs::read_to_string(root.join("notes/projects/Plan.md")).unwrap(),
        "# plan\n"
    );
}

#[test]
fn renaming_a_parent_keeps_the_open_note() {
    let (dir, mut app) = vault_app();
    let root = dir.path().join("notes");
    std::fs::create_dir_all(root.join("notes/projects")).unwrap();
    std::fs::write(root.join("notes/projects/Plan.md"), "# plan\n").unwrap();
    app.reload_tree();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    app.navigate(crate::app::NavigateTo::file(std::path::PathBuf::from(
        "notes/projects/Plan.md",
    )));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    app.modal = Some(Modal::Prompt {
        kind: PromptKind::Rename {
            rel: std::path::PathBuf::from("notes/projects"),
        },
        draft: "work".into(),
        cursor: 4,
    });
    app.submit_prompt();
    assert_eq!(app.editor.rel.as_deref(), Some("notes/work/Plan.md"));
    assert!(app.editor.dirty);
    assert!(app.editor.text().contains('Q'));
    let session =
        dd_vault_core::Session::load(&app.vault.as_ref().unwrap().meta_dir).expect("session");
    assert_eq!(session.note.as_deref(), Some("notes/work/Plan.md"));
    assert_eq!(
        app.jumps.peek_back().map(|jump| jump.rel.clone()),
        Some(std::path::PathBuf::from("notes/hello.md"))
    );
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(std::fs::read_to_string(root.join("notes/work/Plan.md"))
        .unwrap()
        .contains('Q'));
    assert!(!root.join("notes/projects").exists());
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::CONTROL);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/work/Plan.md"));
}

#[test]
fn a_dialog_keeps_its_actions_visible_over_settings() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('Q'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let draft = app.editor.text();
    send_key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert!(app.show_theme);
    send_key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::Leave { .. },
            ..
        })
    ));
    assert!(app.show_theme);
    let shown = buffer_text(&mut app, 80, 24);
    assert!(shown.contains("save and continue"), "{shown}");
    assert!(shown.contains("Esc cancel"), "{shown}");
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert!(app.show_theme);
    assert_eq!(app.editor.text(), draft);
    assert!(app.editor.dirty);
    let mut long = String::from("Consent for notes/a.md\n");
    for n in 0..30 {
        long.push_str(&format!(
            "linked note {n} with a long path notes/folder/item-{n}.md\n"
        ));
    }
    app.modal = Some(Modal::Confirm {
        kind: ConfirmKind::AiSend,
        message: long,
    });
    let shown = buffer_text(&mut app, 80, 16);
    assert!(shown.contains("Consent for notes/a.md"), "{shown}");
    assert!(shown.contains("y confirm"), "{shown}");
    send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let scrolled = buffer_text(&mut app, 80, 16);
    assert!(scrolled.contains("y confirm"), "{scrolled}");
    assert!(scrolled.contains("linked note"), "{scrolled}");
}

#[test]
fn ai_provider_openrouter_prompts_for_key() {
    let (_dir, mut app) = vault_app();
    app.set_ai_provider("openrouter");
    assert_eq!(app.ai.settings.provider, "openrouter");
    assert_eq!(app.ai.settings.resolved_model(), dd_ai::OPENROUTER_MODEL);
    let env_set = std::env::var("OPENROUTER_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .is_some();
    if env_set {
        assert!(app.modal.is_none());
    } else {
        assert!(matches!(
            app.modal,
            Some(Modal::Prompt {
                kind: crate::app::PromptKind::AiKey { .. },
                ..
            })
        ));
    }
}

#[test]
fn ai_provider_ollama_is_local_without_key_prompt() {
    let (_dir, mut app) = vault_app();
    app.set_ai_provider("local");
    assert_eq!(app.ai.settings.provider, "ollama");
    assert_eq!(app.ai.settings.provider_kind(), dd_ai::Kind::Local);
    assert!(app.modal.is_none());
    assert!(app
        .toasts
        .iter()
        .any(|t| t.message.contains("ollama") && t.message.contains("local")));
}

#[test]
fn ai_key_prompt_saves_0600_file() {
    let (dir, mut app) = vault_app();
    app.set_ai_provider("openrouter");
    app.prompt_ai_key(false);
    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('k'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('-'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    let keys = dir.path().join("cfg/ldnddev/ai.keys");
    let text = std::fs::read_to_string(&keys).expect("ai.keys");
    assert!(text.contains("openrouter"), "{text}");
    assert!(text.contains("sk-or"), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let drawn = buffer_text(&mut app, 80, 18);
    assert!(!drawn.contains("sk-or"), "key must not be echoed: {drawn}");
}

#[test]
fn space_z_hides_tree_keeps_chrome() {
    let (_dir, mut app) = vault_app();
    let _ = buffer_text(&mut app, 100, 24);
    assert!(app.tree_area.width > 0);
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    assert!(app.focus);
    let text = buffer_text(&mut app, 100, 24);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 24);
    assert!(lines[0].contains("dd_vault"));
    assert!(lines[23].contains("F1:"));
    assert_eq!(app.tree_area.width, 0);
    assert!(app.preview_area.height > 0, "preview stays in focus mode");
    assert!(text.contains("AI"), "AI card stays in focus mode: {text}");
}

#[test]
fn space_h_zen_hides_tree_preview_ai_keeps_chrome() {
    let (_dir, mut app) = vault_app();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(app.zen);
    let text = buffer_text(&mut app, 100, 24);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 24);
    assert!(lines[0].contains("dd_vault"));
    assert!(lines[23].contains("F1:"));
    assert_eq!(app.tree_area.width, 0);
    assert_eq!(app.preview_area.height, 0);
    assert!(!text.contains("off  <Space>ai"), "{text}");
}

#[test]
fn drag_resizes_tree_split() {
    let (_dir, mut app) = vault_app();
    let _ = buffer_text(&mut app, 120, 24);
    assert_eq!(app.tree_area.width, 48);
    let edge = app.tree_area.x + app.tree_area.width.saturating_sub(1);
    let y = app.tree_area.y + 2;
    let before = app.tree_area.width;
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: edge,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("down");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 36,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("drag");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: 36,
        row: y,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("up");
    let _ = buffer_text(&mut app, 120, 24);
    assert_ne!(app.tree_area.width, before, "tree split should move");
    assert_eq!(app.tree_split, 36);
    assert!(app.tree_hold);
    assert_eq!(app.tree_area.width, 36, "a drag holds the resting width");
    let _ = buffer_text(&mut app, 160, 24);
    assert!(!app.tree_hold, "a resize clears the hold");
    assert_eq!(app.tree_split, 36);
    assert_eq!(app.tree_area.width, 56);
}

#[test]
fn focus_layout_snapshot() {
    let (_dir, mut app) = vault_app();
    app.header_copy = "Files on disk. Opinions in git.".to_string();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('z'), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 100, 24);
    insta::assert_snapshot!(text);
    assert_eq!(app.tree_area.width, 0);
}

#[test]
fn zen_layout_snapshot() {
    let (_dir, mut app) = vault_app();
    app.header_copy = "Files on disk. Opinions in git.".to_string();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('h'), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 100, 24);
    insta::assert_snapshot!(text);
    assert_eq!(app.tree_area.width, 0);
    assert_eq!(app.preview_area.height, 0);
}

#[test]
fn paste_image_writes_asset_and_markdown() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let mut rgba = vec![0u8; 4];
    rgba[0] = 200;
    rgba[3] = 255;
    app.paste_image_rgba(1, 1, &rgba);
    let root = app.vault.as_ref().unwrap().root.clone();
    let assets: Vec<_> = std::fs::read_dir(root.join("assets"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("hello-") && n.ends_with(".png"))
        .collect();
    assert_eq!(assets.len(), 1, "{assets:?}");
    assert!(
        app.editor
            .text()
            .contains(&format!("![](assets/{})", assets[0])),
        "{}",
        app.editor.text()
    );
    assert!(app.editor.dirty);
    let text = buffer_text(&mut app, 100, 28);
    assert!(
        text.contains('▀') || text.contains("[image:"),
        "preview should show the pasted image: {text}"
    );
}

#[test]
fn mermaid_flowchart_draws_in_preview() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(
        root.join("notes/hello.md"),
        "```mermaid\nflowchart LR\n  Open --> Preview\n```\n",
    )
    .unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let text = buffer_text(&mut app, 120, 28);
    assert!(
        text.contains('┌') && text.contains("Open"),
        "flowchart should draw boxes:\n{text}"
    );
    assert!(
        text.contains("Preview") && (text.contains('►') || text.contains('─')),
        "flowchart should show the edge:\n{text}"
    );
}

#[test]
fn preview_table_columns_line_up() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(
        root.join("notes/hello.md"),
        "| Piece | Cost |\n| --- | --- |\n| Neon | $5 |\n| Railway | $1 |\n",
    )
    .unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let text = buffer_text(&mut app, 120, 36);
    let pane = editor_pane(&text, app.preview_inner);
    let lines: Vec<&str> = pane.lines().collect();
    let grid: Vec<&&str> = lines
        .iter()
        .filter(|l| table_bars(l).len() >= 3 && !l.contains("AI") && !l.contains("grok"))
        .collect();
    assert!(grid.len() >= 4, "preview should draw a table box:\n{pane}");
    let bars = table_bars(grid[0]);
    for line in &grid {
        assert_eq!(table_bars(line), bars, "columns drifted:\n{pane}");
    }
    assert!(pane.contains("Neon") && pane.contains("$5"), "{pane}");
    assert!(!pane.contains("| --- |"), "{pane}");
}

fn table_bars(line: &str) -> Vec<usize> {
    let chars: Vec<char> = line.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter_map(|(i, ch)| {
            let junction = matches!(
                ch,
                '│' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼'
            );
            let scrollbar = i + 1 == chars.len() && *ch == '│';
            if junction && !scrollbar {
                Some(i)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn paste_image_without_note_toasts() {
    let (_dir, mut app) = vault_app();
    app.paste_image_rgba(1, 1, &[255, 0, 0, 255]);
    assert!(
        app.toasts.iter().any(|t| t.message.contains("Open a note")),
        "{:?}",
        app.toasts.iter().map(|t| &t.message).collect::<Vec<_>>()
    );
    let root = app.vault.as_ref().unwrap().root.clone();
    let extra: Vec<_> = std::fs::read_dir(root.join("assets"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .collect();
    assert!(extra.is_empty(), "{extra:?}");
}

fn editor_pane(full: &str, area: ratatui::layout::Rect) -> String {
    let lines: Vec<&str> = full.lines().collect();
    let mut out = String::new();
    for y in area.y..area.y.saturating_add(area.height) {
        let line = lines.get(y as usize).copied().unwrap_or("");
        let start = area.x as usize;
        let row: String = line.chars().skip(start).take(area.width as usize).collect();
        out.push_str(&row);
        out.push('\n');
    }
    out
}

#[test]
fn notes_panel_wraps_long_lines() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    let src = format!("{}ZZWRAP", "0123456789".repeat(40));
    std::fs::write(root.join("notes/hello.md"), &src).unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));

    let text = buffer_text(&mut app, 100, 16);
    let pane = editor_pane(&text, app.editor_inner);
    assert!(
        !pane.contains("ZZWRAP"),
        "end of a long line should be below the fold until the caret moves:\n{pane}"
    );
    let width = app.editor_wrap_width();
    let lines: Vec<&str> = pane.lines().collect();
    let gutter = app.editor.gutter_cols() as usize;
    let wrapped = lines[1].chars().nth(gutter).unwrap();
    assert_eq!(
        wrapped,
        src.chars().nth(width).unwrap(),
        "second row should continue the line:\n{pane}"
    );
    assert!(
        lines[1].chars().take(gutter).all(|c| c == ' '),
        "continuation row should not repeat the line number:\n{pane}"
    );

    let inner = app.editor_inner;
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + app.editor.gutter_cols(),
        row: inner.y + 1,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("click");
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: inner.x + app.editor.gutter_cols(),
        row: inner.y + 1,
        modifiers: KeyModifiers::NONE,
    }))
    .expect("up");
    assert_eq!(app.editor.cursor_line_col(), (0, width));

    send_key(&mut app, KeyCode::Char('$'), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 100, 16);
    let pane = editor_pane(&text, app.editor_inner);
    assert!(
        pane.contains("ZZWRAP"),
        "caret at end of a wrapped line should scroll that row into view:\n{pane}"
    );
    assert!(
        app.editor.scroll_off > 0,
        "scroll_off {}",
        app.editor.scroll_off
    );
}

#[test]
fn gx_and_ctrl_enter_open_url_in_default_app() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(
        root.join("notes/hello.md"),
        "See https://example.com/docs now\n",
    )
    .unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let at = app.editor.text().find("example.com").unwrap();
    app.editor.click_to(0, at);
    crate::open_ext::clear_opened();
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(
        crate::open_ext::last_opened().as_deref(),
        Some("https://example.com/docs")
    );

    crate::open_ext::clear_opened();
    send_key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(
        crate::open_ext::last_opened().as_deref(),
        Some("https://example.com/docs")
    );
}

#[test]
fn ctrl_click_opens_labeled_link() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(
        root.join("notes/hello.md"),
        "Go to [the docs](https://example.com/guide).\n",
    )
    .unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let _ = buffer_text(&mut app, 100, 24);
    let at = app.editor.text().find("docs").unwrap();
    let (line, col) = (0usize, at);
    let (x, y) = editor_cell(&app, line, col);
    crate::open_ext::clear_opened();
    app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::CONTROL,
    }))
    .expect("ctrl click");
    assert_eq!(
        crate::open_ext::last_opened().as_deref(),
        Some("https://example.com/guide")
    );
}

fn editor_cell(app: &App, line: usize, col: usize) -> (u16, u16) {
    let _ = line;
    let inner = app.editor_inner;
    let x = inner.x + app.editor.gutter_cols() + col as u16;
    let y = inner.y;
    (x, y)
}

#[test]
fn space_p_reads_preview_and_yanks_rendered_lines() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(
        root.join("notes/hello.md"),
        "# Title\n\nAlpha line.\n\nBeta line.\n",
    )
    .unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let cursor = app.editor.cursor();
    send_key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('P'), KeyModifiers::NONE);
    assert!(app.preview_read);
    assert_eq!(app.pane, Pane::Preview);
    let _ = buffer_text(&mut app, 100, 24);
    assert_eq!(app.editor_area.width, 0);
    assert_eq!(app.tree_area.width, 0);
    assert!(app.preview_area.height > 10);
    assert!(
        app.preview_lines.iter().any(|l| l.contains("Alpha")),
        "{:?}",
        app.preview_lines
    );
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains("reading"), "{text}");

    send_key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    for _ in 0..6 {
        send_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    }
    let yanked = app.preview_yank_text();
    assert!(yanked.contains("Title"), "{yanked}");
    assert!(
        yanked.contains("Alpha") || yanked.contains("Beta"),
        "{yanked}"
    );
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.preview_visual.is_none());

    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.preview_read);
    assert_eq!(app.pane, Pane::Editor);
    assert_eq!(app.editor.cursor(), cursor);
}

#[test]
fn notes_panel_wraps_on_words_with_right_pad() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    let src = "word ".repeat(40);
    std::fs::write(root.join("notes/hello.md"), &src).unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));

    let text = buffer_text(&mut app, 100, 16);
    let pane = editor_pane(&text, app.editor_inner);
    let mut saw_word = false;
    for line in pane.lines() {
        if !line.contains("word") {
            continue;
        }
        saw_word = true;
        let last = line.chars().last().unwrap_or(' ');
        assert!(
            last == ' ' || last == '│' || last == '█',
            "notes text should stop before the right edge:\n{pane}"
        );
        let gutter = app.editor.gutter_cols() as usize;
        let content: String = line.chars().skip(gutter).collect();
        let trimmed = content.trim_end_matches([' ', '│', '█']);
        assert!(
            trimmed.is_empty() || trimmed.ends_with("word"),
            "wrap should keep whole words:\n{pane}"
        );
    }
    assert!(saw_word, "expected wrapped words:\n{pane}");
}

#[test]
fn notes_panel_wrap_can_be_disabled() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("plain");
    let vault = init(&root).expect("init");
    std::fs::write(vault.meta_dir.join("config.toml"), "wrap = false\n").unwrap();
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.toasts.clear();
    assert!(!app.wrap_notes);

    let root = app.vault.as_ref().unwrap().root.clone();
    let src = format!("{}ZZWRAP", "0123456789".repeat(40));
    std::fs::write(root.join("notes/hello.md"), &src).unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    send_key(&mut app, KeyCode::Char('$'), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 100, 16);
    let pane = editor_pane(&text, app.editor_inner);
    assert!(
        app.editor.scroll_x > 0,
        "wrap = false should pan a long line: {}",
        app.editor.scroll_x
    );
    let gutter = app.editor.gutter_cols() as usize;
    let row = pane.lines().next().unwrap_or("");
    let content: String = row.chars().skip(gutter).collect();
    let trimmed = content.trim_end_matches([' ', '│', '█']);
    assert!(
        trimmed.ends_with("ZZWRAP"),
        "wrap = false should keep the caret on screen:\n{pane}"
    );
    assert_eq!(app.editor.scroll_off, 0);
}

#[test]
fn notes_panel_shows_scrollbar_when_content_overflows() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    let body: String = (1..=80).map(|i| format!("line {i}\n")).collect();
    std::fs::write(root.join("notes/hello.md"), &body).unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));

    let text = buffer_text(&mut app, 100, 24);
    let pane = editor_pane(&text, app.editor_inner);
    let last_col: String = pane
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.chars().last().unwrap_or(' '))
        .collect();
    assert!(
        last_col.contains('│') || last_col.contains('█'),
        "notes pane should paint a scrollbar in the last column:\n{pane}"
    );
}

#[test]
fn notes_mouse_scroll_can_pass_caret() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    let body: String = (1..=80).map(|i| format!("line {i}\n")).collect();
    std::fs::write(root.join("notes/hello.md"), &body).unwrap();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let _ = buffer_text(&mut app, 100, 24);
    assert_eq!(app.editor.cursor_line_col().0, 0);
    assert_eq!(app.editor.scroll, 0);

    let area = app.editor_area;
    for _ in 0..5 {
        app.handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: area.x + 2,
            row: area.y + 2,
            modifiers: KeyModifiers::NONE,
        }))
        .expect("wheel");
    }
    let _ = buffer_text(&mut app, 100, 24);
    assert!(
        app.editor.scroll >= 3,
        "wheel should pan past the caret: scroll {}",
        app.editor.scroll
    );
    assert_eq!(app.editor.cursor_line_col().0, 0);

    send_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    let _ = buffer_text(&mut app, 100, 24);
    assert_eq!(app.editor.cursor_line_col().0, 1);
    assert!(
        app.editor.scroll <= app.editor.cursor_line_col().0,
        "hjkl should bring the caret back on screen: scroll {}",
        app.editor.scroll
    );
}

#[test]
fn poll_timeout_rests_without_pending_work() {
    let app = chrome_app();
    assert_eq!(app.poll_timeout(), REST_POLL);
}

#[test]
fn poll_timeout_is_busy_frame_when_git_runs() {
    let mut app = chrome_app();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.git_rx = Some(rx);
    assert_eq!(app.poll_timeout(), BUSY_POLL);
}

#[test]
fn poll_timeout_wakes_for_index_and_toasts() {
    let mut app = chrome_app();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.index_rx = Some(rx);
    assert_eq!(app.poll_timeout(), CHANNEL_POLL);

    let mut app = chrome_app();
    app.push_toast(ToastLevel::Info, "hi");
    let wait = app.poll_timeout();
    assert!(wait <= crate::toasts::TOAST_TTL);
    assert!(wait > Duration::from_millis(0));
}

#[test]
fn mouse_move_does_not_need_redraw() {
    let mut app = chrome_app();
    let redraw = app
        .handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        }))
        .expect("mouse");
    assert!(!redraw);
}

#[test]
fn key_release_does_not_need_redraw() {
    let mut app = chrome_app();
    let redraw = app
        .handle_event(Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('j'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        )))
        .expect("key");
    assert!(!redraw);
    assert_eq!(app.tree.selected, 0);
}

#[test]
fn resize_needs_redraw() {
    let mut app = chrome_app();
    let redraw = app.handle_event(Event::Resize(120, 40)).expect("resize");
    assert!(redraw);
}

#[test]
fn unbound_key_does_not_need_redraw() {
    let mut app = chrome_app();
    app.pane = Pane::Preview;
    let redraw = app
        .handle_event(Event::Key(KeyEvent::new(
            KeyCode::Char('x'),
            KeyModifiers::NONE,
        )))
        .expect("key");
    assert!(!redraw);
}

#[test]
fn mouse_up_without_drag_does_not_need_redraw() {
    let mut app = chrome_app();
    let redraw = app
        .handle_event(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        }))
        .expect("mouse");
    assert!(!redraw);
}

#[test]
fn motion_key_needs_redraw() {
    let (_dir, mut app) = vault_app();
    let redraw = app
        .handle_event(Event::Key(KeyEvent::new(
            KeyCode::Char('j'),
            KeyModifiers::NONE,
        )))
        .expect("key");
    assert!(redraw);
    assert!(app.tree.selected > 0);
}

#[test]
fn quiet_reindex_finish_does_not_need_redraw() {
    let mut app = chrome_app();
    app.quiet_reindex = true;
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Ok(ReindexReport {
        markdown_files: 0,
        other_files: 0,
        notes_indexed: 0,
    }))
    .unwrap();
    app.index_rx = Some(rx);
    assert!(!app.poll_index());
    assert!(app.index_rx.is_none());
}

#[test]
fn noisy_reindex_finish_needs_redraw() {
    let mut app = chrome_app();
    app.quiet_reindex = false;
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Ok(ReindexReport {
        markdown_files: 1,
        other_files: 0,
        notes_indexed: 1,
    }))
    .unwrap();
    app.index_rx = Some(rx);
    assert!(app.poll_index());
    assert!(app.index_rx.is_none());
}

#[test]
fn watch_ignores_open_keeps_writes() {
    assert!(!is_watch_content_kind(EventKind::Access(AccessKind::Open(
        AccessMode::Any
    ))));
    assert!(!is_watch_content_kind(EventKind::Access(
        AccessKind::Close(AccessMode::Read)
    )));
    assert!(!is_watch_content_kind(EventKind::Access(AccessKind::Read)));
    assert!(is_watch_content_kind(EventKind::Access(AccessKind::Close(
        AccessMode::Write
    ))));
    assert!(is_watch_content_kind(EventKind::Modify(ModifyKind::Data(
        DataChange::Any
    ))));
    assert!(is_watch_content_kind(EventKind::Any));
}

#[test]
fn preview_cache_skips_rebuild_until_edit_or_resize() {
    let (_dir, mut app) = vault_app();
    app.load_note(std::path::PathBuf::from("notes/hello.md"));
    let _ = buffer_text(&mut app, 100, 24);
    let first = app.preview_builds;
    assert!(first >= 1, "first draw should build the preview");
    let _ = buffer_text(&mut app, 100, 24);
    assert_eq!(app.preview_builds, first, "unchanged buffer reuses cache");

    let _ = buffer_text(&mut app, 120, 24);
    assert!(
        app.preview_builds > first,
        "wider pane should rebuild preview"
    );
    let after_resize = app.preview_builds;

    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let _ = buffer_text(&mut app, 120, 24);
    assert!(
        app.preview_builds > after_resize,
        "edit should rebuild preview"
    );
}

fn write_link_notes(app: &mut App) {
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/world.md"), "# World\n\n## Section\nbody\n").unwrap();
    std::fs::write(root.join("notes/hello.md"), "See [[World]] here\n").unwrap();
    app.reload_tree();
}

#[test]
fn gf_follows_existing_wikilink() {
    let (_dir, mut app) = vault_app();
    write_link_notes(&mut app);
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    let at = app.editor.text().find("World").expect("link");
    app.editor.restore_view(at, 0, 0);
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/world.md"));
    assert_eq!(app.pane, Pane::Editor);
}

#[test]
fn enter_follows_wikilink_in_normal() {
    let (_dir, mut app) = vault_app();
    write_link_notes(&mut app);
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    let at = app.editor.text().find("World").expect("link");
    app.editor.restore_view(at, 0, 0);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/world.md"));
}

#[test]
fn gf_jumps_to_heading() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/world.md"), "# World\n\n## Section\nbody\n").unwrap();
    std::fs::write(root.join("notes/hello.md"), "See [[World#Section]]\n").unwrap();
    app.reload_tree();
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    let at = app.editor.text().find("World").expect("link");
    app.editor.restore_view(at, 0, 0);
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/world.md"));
    assert_eq!(app.editor.cursor_line_col().0, 2);
}

#[test]
fn backlinks_finder_lists_the_line_and_kind() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/target.md"), "# Target\n").unwrap();
    std::fs::write(
        root.join("notes/from.md"),
        "See [[target#Heading|Alias]] and ![[target]].\n",
    )
    .unwrap();
    let vault = app.vault.clone().unwrap();
    dd_vault_core::Index::rebuild(&vault).unwrap();
    app.index = Some(dd_vault_core::Index::open(&vault.meta_dir).unwrap());
    app.open_file(std::path::PathBuf::from("notes/target.md"));
    app.open_finder(FinderKind::Backlinks);
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("Backlinks"), "{text}");
    assert!(text.contains("line 1 · wikilink"), "{text}");
    assert!(text.contains("line 1 · embed"), "{text}");
    insta::assert_snapshot!(text);
}

#[test]
fn link_map_shows_outgoing_and_backlinks() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/target.md"), "# Target\n").unwrap();
    std::fs::write(
        root.join("notes/from.md"),
        "See [[target]] and [[missing]].\n",
    )
    .unwrap();
    let vault = app.vault.clone().unwrap();
    dd_vault_core::Index::rebuild(&vault).unwrap();
    app.index = Some(dd_vault_core::Index::open(&vault.meta_dir).unwrap());
    app.open_file(std::path::PathBuf::from("notes/target.md"));
    app.open_finder(FinderKind::LinkMap);
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("Outgoing"), "{text}");
    assert!(text.contains("(none)"), "{text}");
    assert!(text.contains("Backlinks"), "{text}");
    assert!(text.contains("from"), "{text}");
    assert!(text.contains("line 1 · wikilink"), "{text}");
    insta::assert_snapshot!(text);
    send_key(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        app.modal.is_some(),
        "a heading or empty row does not open a note"
    );
}

#[test]
fn local_graph_draws_links_and_tab_enter_recentres() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/target.md"), "# Target\nSee [[from]].\n").unwrap();
    std::fs::write(root.join("notes/from.md"), "# From\nSee [[target]].\n").unwrap();
    std::fs::write(root.join("notes/other.md"), "# Other\nSee [[target]].\n").unwrap();
    let vault = app.vault.clone().unwrap();
    dd_vault_core::Index::rebuild(&vault).unwrap();
    app.index = Some(dd_vault_core::Index::open(&vault.meta_dir).unwrap());
    app.open_file(std::path::PathBuf::from("notes/target.md"));
    app.open_local_graph();
    let text = buffer_text(&mut app, 120, 40);
    assert!(text.contains("Link graph"), "{text}");
    assert!(text.contains("Links here"), "{text}");
    assert!(text.contains("Links out"), "{text}");
    assert!(text.contains("From"), "{text}");
    assert!(text.contains("Other"), "{text}");
    assert!(text.contains('◆'), "{text}");
    send_key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let opened = app.editor.rel.clone().unwrap_or_default();
    assert!(
        opened == "notes/from.md" || opened == "notes/other.md",
        "{opened}"
    );
    assert!(matches!(app.modal, Some(Modal::LocalGraph { .. })));
    let again = buffer_text(&mut app, 120, 40);
    assert!(again.contains("Link graph"), "{again}");
    assert!(again.contains("Target"), "{again}");
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    app.open_finder(FinderKind::LinkMap);
    let map = buffer_text(&mut app, 80, 24);
    assert!(map.contains("Link map"), "{map}");
}

#[test]
fn gf_exact_path_opens_that_note_and_a_short_name_asks() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::create_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(root.join("a/Plan.md"), "---\ntitle: Plan\n---\n# Plan\n").unwrap();
    std::fs::write(root.join("b/Plan.md"), "---\ntitle: Plan\n---\n# Plan\n").unwrap();
    std::fs::write(
        root.join("notes/source.md"),
        "See [[b/Plan.md]] and [[Plan]].\n",
    )
    .unwrap();
    let vault = app.vault.clone().unwrap();
    dd_vault_core::Index::rebuild(&vault).unwrap();
    app.index = Some(dd_vault_core::Index::open(&vault.meta_dir).unwrap());
    app.reload_tree();
    app.open_file(std::path::PathBuf::from("notes/source.md"));
    app.follow_target("b/Plan.md", None);
    assert_eq!(app.editor.rel.as_deref(), Some("b/Plan.md"));
    app.open_file(std::path::PathBuf::from("notes/source.md"));
    app.follow_target("Plan", None);
    match &app.modal {
        Some(Modal::Finder {
            kind: FinderKind::Files,
            hits,
            ..
        }) => {
            let paths: Vec<_> = hits.iter().map(|hit| hit.path.as_str()).collect();
            assert!(paths.contains(&"a/Plan.md"), "{paths:?}");
            assert!(paths.contains(&"b/Plan.md"), "{paths:?}");
        }
        other => panic!("expected a chooser, got {other:?}"),
    }
    app.modal = None;
    app.follow_target("missing/Plan.md", None);
    assert_ne!(app.editor.rel.as_deref(), Some("a/Plan.md"));
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::CreateNote { .. },
            ..
        })
    ));
}

#[test]
fn finder_says_indexing_or_unavailable() {
    let (_dir, mut app) = vault_app();
    app.index = None;
    app.index_rx = None;
    app.open_finder(FinderKind::Files);
    assert_eq!(app.finder_empty, "Search unavailable");
    assert!(matches!(
        app.modal,
        Some(Modal::Finder { ref hits, .. }) if hits.is_empty()
    ));
    let (_tx, rx) = std::sync::mpsc::channel();
    app.index_rx = Some(rx);
    app.open_finder(FinderKind::Files);
    assert_eq!(app.finder_empty, "Indexing");
}

#[test]
fn gf_missing_wikilink_confirms_create() {
    let (_dir, mut app) = vault_app();
    let root = app.vault.as_ref().unwrap().root.clone();
    std::fs::write(root.join("notes/hello.md"), "See [[Missing]]\n").unwrap();
    app.reload_tree();
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    let at = app.editor.text().find("Missing").expect("link");
    app.editor.restore_view(at, 0, 0);
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::Confirm {
            kind: ConfirmKind::CreateNote { .. },
            ..
        })
    ));
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/Missing.md"));
    assert!(root.join("notes/Missing.md").is_file());
    assert!(
        app.editor.text().contains("# Missing"),
        "{}",
        app.editor.text()
    );
}

#[test]
fn jumplist_ctrl_o_and_i() {
    let (_dir, mut app) = vault_app();
    write_link_notes(&mut app);
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    app.editor.restore_view(4, 0, 0);
    app.open_file(std::path::PathBuf::from("notes/world.md"));
    assert_eq!(app.editor.rel.as_deref(), Some("notes/world.md"));
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/hello.md"));
    assert_eq!(app.editor.cursor(), 4);
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::CONTROL);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/world.md"));
}

#[test]
fn session_restores_note_caret_and_zen() {
    let (_dir, mut app) = vault_app();
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    app.editor.restore_view(3, 0, 0);
    app.zen = true;
    app.save_session();
    let vault = app.vault.clone().unwrap();
    let paths = app.paths.clone();
    let mut app2 = chrome_app();
    app2.paths = paths;
    app2.set_open_vault(vault);
    assert_eq!(app2.editor.rel.as_deref(), Some("notes/hello.md"));
    assert_eq!(app2.editor.cursor(), 3);
    assert!(app2.zen);
    assert_eq!(app2.pane, Pane::Editor);
    assert!(app2.tree.expanded.contains(std::path::Path::new("notes")));
    assert!(app2
        .tree
        .visible()
        .iter()
        .any(|r| r.name == "hello.md" && r.marker == Some('●')));
    assert!(app2.tree.visible().iter().any(|r| r.name == "assets/"));
}

#[test]
fn reveal_opens_the_parent_folder() {
    let (dir, mut app) = vault_app();
    app.open_file(std::path::PathBuf::from("notes/hello.md"));
    assert_eq!(
        app.tree.selected_rel(),
        Some(std::path::PathBuf::from("notes/hello.md"))
    );
    assert!(app.tree.visible().iter().any(|r| r.name == "assets/"));
    let daily = dir.path().join("notes/notes/daily");
    std::fs::write(daily.join("x.md"), "# x\n").unwrap();
    app.reload_tree();
    app.open_file(std::path::PathBuf::from("notes/daily/x.md"));
    let names: Vec<_> = app.tree.visible().iter().map(|r| r.name.clone()).collect();
    assert!(names.iter().any(|n| n == "x.md"), "{names:?}");
    assert!(names.iter().any(|n| n == "hello.md"), "{names:?}");
    assert!(names.iter().any(|n| n == "assets/"), "{names:?}");
    assert_eq!(
        app.tree.selected_rel(),
        Some(std::path::PathBuf::from("notes/daily/x.md"))
    );
    assert!(app
        .tree
        .expanded
        .contains(std::path::Path::new("notes/daily")));
}

#[test]
fn tree_long_name_keeps_start_and_extension() {
    let (dir, mut app) = vault_app();
    let long = "2026-10-31-client-workshop-notes.md";
    std::fs::write(dir.path().join("notes/notes").join(long), "# x\n").unwrap();
    app.reload_tree();
    let idx = app
        .tree
        .visible()
        .iter()
        .position(|r| r.name == long)
        .expect("long note");
    app.tree.selected = idx;
    app.tree_split = 18;
    let text = buffer_text(&mut app, 100, 24);
    assert!(text.contains('…'), "{text}");
    assert!(text.contains("notes.md"), "{text}");
    assert!(!text.contains(long), "{text}");
}

#[test]
fn middle_ellipsis_keeps_extension() {
    let name = "2026-10-31-client-workshop-notes.md";
    assert_eq!(
        crate::tree::middle_ellipsis(name, 21),
        "2026-10-31-c…notes.md"
    );
    assert_eq!(crate::tree::middle_ellipsis("hello.md", 21), "hello.md");
    assert_eq!(
        crate::tree::left_ellipsis("notes/projects/client", 12),
        "…/client"
    );
    assert_eq!(crate::tree::name_column_budget(20, 5, 10), 17);
    assert_eq!(crate::tree::name_column_budget(20, 5, 3), 18);
}

#[test]
fn config_preview_applies_when_no_session() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("plain");
    let vault = init(&root).expect("init");
    std::fs::write(vault.meta_dir.join("config.toml"), "preview = false\n").unwrap();
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    assert!(!app.preview_visible);
}

fn type_str(app: &mut App, text: &str) {
    for ch in text.chars() {
        send_key(app, KeyCode::Char(ch), KeyModifiers::NONE);
    }
}

#[test]
fn first_launch_creates_a_vault_and_reopens_the_note() {
    let dir = tempfile::tempdir().expect("tmp");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.apply_initial_vault(None);
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("Create vault"), "{text}");
    assert!(text.contains("Open existing vault"), "{text}");
    send_key(&mut app, KeyCode::Char('G'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::VaultPicker { selected: 1 })
    ));
    send_key(&mut app, KeyCode::Char('g'), KeyModifiers::NONE);
    assert!(matches!(
        app.modal,
        Some(Modal::VaultPicker { selected: 0 })
    ));

    let dest = dir.path().join("fresh");
    send_key(&mut app, KeyCode::Char('c'), KeyModifiers::NONE);
    type_str(&mut app, &dest.to_string_lossy());
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Confirm {
            message,
            kind: ConfirmKind::MakeVault { create: true, .. },
        }) => assert!(message.contains(&dest.display().to_string()), "{message}"),
        other => panic!("create should name the path, got {other:?}"),
    }
    assert!(!dest.join(".dd_vault-fresh").exists());
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(app.vault.as_ref().map(|v| v.name.as_str()), Some("fresh"));
    app.pane = Pane::Editor;
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("New note"), "{text}");
    assert!(text.contains("Today's note"), "{text}");

    send_key(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
    type_str(&mut app, "Hello");
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Confirm { message, .. }) => {
            assert!(message.contains("notes/Hello.md"), "{message}")
        }
        other => panic!("new note should name the file, got {other:?}"),
    }
    assert!(!dest.join("notes/Hello.md").exists());
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/Hello.md"));
    assert!(dest.join("notes/Hello.md").is_file());
    app.save_session();

    let mut again = chrome_app();
    again.paths = Some(Paths::new(dir.path().join("cfg")));
    again.registry = Registry::load(again.paths.as_ref().unwrap()).expect("registry");
    again.apply_initial_vault(None);
    assert_eq!(again.editor.rel.as_deref(), Some("notes/Hello.md"));
    assert!(
        again.editor.text().contains("Hello"),
        "{}",
        again.editor.text()
    );
}

#[test]
fn opening_a_plain_folder_does_not_init_it() {
    let dir = tempfile::tempdir().expect("tmp");
    let plain = dir.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.apply_initial_vault(None);
    send_key(&mut app, KeyCode::Char('o'), KeyModifiers::NONE);
    type_str(&mut app, &plain.to_string_lossy());
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Confirm {
            message,
            kind: ConfirmKind::MakeVault { create: false, .. },
        }) => assert!(message.contains(&plain.display().to_string()), "{message}"),
        other => panic!("open should name the path, got {other:?}"),
    }
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.vault.is_none());
    assert!(
        matches!(
            app.modal,
            Some(Modal::Confirm {
                kind: ConfirmKind::MakeVault { .. },
                ..
            })
        ),
        "a failed open stays on the confirm"
    );
    assert!(!plain.join(".dd_vault-plain").exists());
    assert!(plain.read_dir().unwrap().next().is_none());
}

#[test]
fn untitled_draft_survives_cancel_and_saves() {
    let (dir, mut app) = vault_app();
    app.pane = Pane::Editor;
    send_key(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('X'), KeyModifiers::NONE);
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("Untitled"), "{text}");
    assert!(text.contains('X'), "{text}");
    assert!(!text.contains("open a note from the tree"), "{text}");
    let caret = app.editor.cursor_line_col();

    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(matches!(
        app.modal,
        Some(Modal::Prompt {
            kind: PromptKind::SaveAs,
            ..
        })
    ));
    send_key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.modal.is_none());
    assert_eq!(app.editor.text(), "X");
    assert!(app.editor.dirty);
    assert_eq!(app.editor.cursor_line_col(), caret);

    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    type_str(&mut app, "First");
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    match &app.modal {
        Some(Modal::Confirm { message, .. }) => {
            assert!(message.contains("notes/First.md"), "{message}")
        }
        other => panic!("save should name the file, got {other:?}"),
    }
    send_key(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
    assert_eq!(app.editor.text(), "X");
    assert!(app.editor.dirty);
    assert!(!dir.path().join("notes/notes/First.md").exists());

    send_key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    type_str(&mut app, "First");
    send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    send_key(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert_eq!(app.editor.rel.as_deref(), Some("notes/First.md"));
    assert!(!app.editor.dirty);
    let saved = std::fs::read_to_string(dir.path().join("notes/notes/First.md")).unwrap();
    assert!(saved.contains('X'), "{saved}");
}

#[test]
fn focused_tree_covers_the_editor_and_keeps_its_layout() {
    let (_dir, mut app) = vault_app();
    app.pane = Pane::Tree;
    for (width, resting, focused) in [(80u16, 20u16, 32u16), (120, 30, 48), (160, 32, 56)] {
        let _ = buffer_text(&mut app, width, 24);
        assert_eq!(app.tree_area.width, focused, "focused {width}");
        assert_eq!(
            app.editor_area.x, resting,
            "editor stays at the resting edge"
        );
        assert_eq!(app.editor_area.width, width - resting);
        assert_eq!(
            app.tree_split, 0,
            "the overlay is not written into the split"
        );
    }
    let _ = buffer_text(&mut app, 120, 24);
    let wrap = app.editor_wrap_width();
    let editor_w = app.editor_area.width;
    app.pane = Pane::Editor;
    let _ = buffer_text(&mut app, 120, 24);
    assert_eq!(app.tree_area.width, 30);
    assert_eq!(app.editor_area.width, editor_w);
    assert_eq!(app.editor_wrap_width(), wrap);
    app.pane = Pane::Tree;
    app.widen_tree = false;
    let _ = buffer_text(&mut app, 120, 24);
    assert_eq!(app.tree_area.width, 30);
    app.widen_tree = true;
    app.tree_split = 50;
    let _ = buffer_text(&mut app, 120, 24);
    assert_eq!(app.tree_area.width, 50, "a wider split does not shrink");
    app.tree_split = 36;
    let _ = buffer_text(&mut app, 120, 24);
    assert_eq!(app.tree_area.width, 48);
    assert_eq!(app.editor_area.x, 36);
    app.save_session();
    app.tree_split = 12;
    app.widen_tree = false;
    app.restore_session();
    assert_eq!(app.tree_split, 36);
    assert!(app.widen_tree);
}

#[test]
fn narrow_tree_is_a_drawer_until_the_terminal_widens() {
    let (_dir, mut app) = vault_app();
    app.pane = Pane::Editor;
    let wide = buffer_text(&mut app, 80, 24);
    assert!(app.tree_area.width > 0, "{wide}");
    assert!(app.editor_area.x > app.tree_area.x);

    app.pane = Pane::Editor;
    let narrow = buffer_text(&mut app, 79, 24);
    assert_eq!(app.tree_area.width, 0);
    assert!(narrow.contains("Space e"), "{narrow}");

    app.pane = Pane::Tree;
    let drawer = buffer_text(&mut app, 79, 16);
    assert!(app.tree_area.width > 0);
    assert!(drawer.contains("notes/"), "{drawer}");

    let _ = buffer_text(&mut app, 60, 16);
    assert!(app.tree_area.width > 0);
    assert_eq!(app.editor_area.x, app.tree_area.x);

    app.pane = Pane::Tree;
    let _ = buffer_text(&mut app, 80, 24);
    assert!(app.editor_area.x > app.tree_area.x);
}

#[test]
fn finder_and_palette_scroll_with_the_selection() {
    let mut app = chrome_app();
    let hits: Vec<FileHit> = (0..36)
        .map(|i| FileHit {
            path: format!("notes/note-{i:02}.md"),
            title: format!("note-{i:02}"),
            snippet: None,
            heading: None,
            at: None,
        })
        .collect();
    app.modal = Some(Modal::Finder {
        kind: FinderKind::Files,
        query: String::new(),
        cursor: 0,
        selected: 0,
        hits,
    });
    for _ in 0..19 {
        send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("note-19"), "{text}");
    assert!(text.contains("20 of 36"), "{text}");
    assert!(!text.contains("note-00"), "{text}");
    let shorter = buffer_text(&mut app, 80, 14);
    assert!(shorter.contains("note-19"), "{shorter}");
    assert!(!shorter.contains("note-00"), "{shorter}");

    app.modal = Some(Modal::Finder {
        kind: FinderKind::Files,
        query: String::new(),
        cursor: 0,
        selected: 0,
        hits: Vec::new(),
    });
    let empty = buffer_text(&mut app, 80, 24);
    assert!(empty.contains("No matches"), "{empty}");

    app.modal = None;
    app.open_palette();
    for _ in 0..40 {
        send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    let palette = buffer_text(&mut app, 80, 24);
    assert!(palette.contains("Git push"), "{palette}");
    assert!(palette.contains("37 of 37"), "{palette}");
    assert!(!palette.contains("Save note"), "{palette}");
}

#[test]
fn narrowing_a_finder_keeps_the_remaining_hit_visible() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("notes");
    let vault = init(&root).expect("init");
    for i in 0..8 {
        std::fs::write(
            root.join(format!("notes/note-{i:02}.md")),
            format!("# note-{i:02}\n"),
        )
        .unwrap();
    }
    std::fs::write(root.join("notes/zebra.md"), "# zebra\n").unwrap();
    dd_vault_core::reindex(&vault).expect("reindex");
    let mut app = chrome_app();
    app.paths = Some(Paths::new(dir.path().join("cfg")));
    app.set_open_vault(vault);
    app.index_rx = None;
    app.open_finder(FinderKind::Files);
    for _ in 0..20 {
        send_key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    }
    type_str(&mut app, "zebra");
    let text = buffer_text(&mut app, 80, 24);
    assert!(text.contains("zebra"), "{text}");
    assert!(text.contains("1 of 1"), "{text}");
    assert!(!text.contains("note-00"), "{text}");
}
