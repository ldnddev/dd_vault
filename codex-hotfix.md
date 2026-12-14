# dd_vault UX and polish backlog

Reviewed v0.1.18 on Linux, December 13, 2026. These are recommendations. An unchecked box means the fix and its regression check are still open.

**Start with draft protection and the 14-row crash.** A writer should be able to switch vaults, resize the terminal and return from another editor without wondering which copy of a note survived. After that, the biggest everyday gains are a useful first screen, predictable search and a caret that stays visible.

Keep the keyboard-first workflow, shared Markdown files, live preview and session restore. The command palette already pairs actions with shortcuts, and the desktop preview gives headings a clear hierarchy. Build on those strengths.

## P0 · Protect writing before release

- [x] **01 · Guard every vault change and exit.** In the terminal, edit a saved note, press Esc, then `Space v v` and Enter on the current vault. The old text returns without a warning. Both apps replace the editor on picker activation and clear it when forgetting the active vault. Make reselecting the current vault a no-op. Offer **Save and continue**, **Discard** and **Cancel** before leaving a modified note. Route desktop window close through the same decision as Ctrl+Q.
  - **Check** switching vaults, forgetting the active vault, quitting and closing the window. Cancel or a failed save must preserve the text, undo history, caret and active vault. Forgetting an unrelated vault should leave the editor alone.
  - **Code** [terminal vault lifecycle](crates/dd_tui/src/app.rs) and [desktop shell](crates/dd_gpui/src/shell.rs) in `open_picker_selection`, `forget_vault`, `request_quit` and window setup.

- [x] **02 · Survive a resize to 14 terminal rows.** Reproduced a panic at 80×14 with preview on. The body has 10 rows and the split calls `clamp(6, 5)`. Hide the split when there is insufficient room, retain the user's preview preference and restore it when the terminal grows.
  - **Check** a live resize from 80×24 through heights 15, 14 and 13 and back with unsaved text, both automatic and dragged splits. Keep the caret and focus in a visible pane.
  - **Code** [render_body](crates/dd_tui/src/draw.rs#L266) and [pane cycling](crates/dd_tui/src/app.rs).

- [x] **03 · Treat Keep as a decision about one disk version.** In a terminal test, declining reload, saving, then changing the same file externally again left the editor showing stale text with no warning. Both apps suppress future events by path. Track the disk version the user saw, clear suppression on save or reopen and check for newer changes before writing. Offer **Compare**, **Save a copy** and **Reload** when both copies changed.
  - **Check** two consecutive external edits, a delete and recreate, and an external write just before Ctrl+S. Never overwrite an unseen revision silently. A normal save should produce no conflict prompt.
  - **Code** [watcher](crates/dd_tui/src/watch.rs), [confirmation keys](crates/dd_tui/src/events.rs), [save_note](crates/dd_tui/src/app.rs) and [desktop watch and save](crates/dd_gpui/src/shell.rs).

- [x] **04 · Keep delayed AI edits attached to the original note.** A scripted terminal response requested in `one.md` inserted into `two.md` when the active note changed before completion. Both completion handlers use the current editor. Capture vault, note, revision and replacement range when submitting. If anything changed, hold the result for review with **Open original**, **Copy** and **Dismiss**.
  - **Check** a delayed rewrite while switching notes, switching vaults or editing the selection. The new note stays untouched and an accepted rewrite can be undone in one step.
  - **Code** [PendingAi and finish_ai_ok](crates/dd_tui/src/ai.rs), [AiInsert](crates/dd_gpui/src/ai_card.rs) and [apply_ai_insert](crates/dd_gpui/src/shell.rs).

## P1 · Make common tasks dependable

### Editing and recovery

- [x] **05 · Keep the last good file on a failed save.** [write_nofollow](crates/dd_vault_core/src/fs_ops.rs#L284) truncates the destination before writing. A short write or full disk can leave a partial note. Write a temporary sibling, flush it and replace the target only on success. Preserve permissions and existing vault path and symlink safeguards. Keep a visible **Save failed** message with **Retry** and **Save a copy**. Test an injected write failure and verify the original bytes survive and the draft remains editable.

- [x] **06 · Only clear unsaved status after navigation succeeds.** Confirming discard for a missing destination left the old edits on screen with the unsaved marker cleared in a terminal test. Load the destination before replacing the old editor. A failed open must leave the old note marked modified and prompt again on quit. See [confirm_action](crates/dd_tui/src/tree.rs), [navigate_clean](crates/dd_tui/src/nav.rs) and [handle_confirm](crates/dd_gpui/src/shell.rs).

- [x] **07 · Make deletion recoverable.** The [tree](crates/dd_tui/src/tree.rs) and [desktop](crates/dd_gpui/src/shell.rs) accept Enter for deletion. [delete_entry](crates/dd_vault_core/src/fs_ops.rs#L155) recursively removes folders and both apps clear an affected editor. Show the path, item count and unsaved work at risk. Default to Cancel, require an explicit destructive choice and offer a recoverable trash action. Verify a nested folder can be restored without overwriting newer files.

- [x] **08 · Keep an open note attached when its folder moves.** Both rename handlers update the editor only on an exact path match. Renaming `projects` with `projects/Plan.md` open can leave a stale save path. Remap descendant paths in the editor, history and session before watcher events arrive. Rename a parent of a modified note, save, jump back and reopen. The old folder must stay gone. See [submit_prompt](crates/dd_tui/src/tree.rs) and [submit_rename](crates/dd_gpui/src/shell.rs).

- [x] **09 · Give the active dialog the whole interaction.** At 80×24, F1 then Ctrl+Q with unsaved changes showed only “Discard unsaved changes” and “y confirm   n / Esc can” because Settings covered the right half. Paint the active dialog last, reserve its action row, wrap or scroll long content and route input only to that dialog. Verify Esc returns to Settings with the draft intact. Test long paths and AI consent with several linked notes so users can inspect everything being sent. See [draw and render_confirm](crates/dd_tui/src/draw.rs), [handle_theme](crates/dd_tui/src/events.rs) and desktop [confirm_bar](crates/dd_gpui/src/shell.rs).

### First use and navigation

- [x] **10 · Give first launch a working next step.** With no registry the terminal advertises `Space v v`, which leads to a temporary shell instruction. A fresh desktop install also points users to the CLI. Offer persistent **Create vault** and **Open existing vault** actions, then **New note** and **Today’s note**. Show the destination before creating anything. Verify a first-time user can create, save and reopen a note without leaving either app. Reuse [init and open](crates/dd_vault_core/src/vault.rs) from [apply_initial_vault](crates/dd_tui/src/app.rs) and [picker_body](crates/dd_gpui/src/shell.rs).

- [x] **11 · Prevent invisible typing in an empty vault.** In a fresh terminal vault, `Tab`, `i`, `X` marked an unnamed buffer modified while the screen still read “open a note from the tree”. Ctrl+S has no filename. Turn the first edit or paste into a visible **Untitled** draft and prompt for a name on save. Verify the first character survives naming, cancel and retry. See [render_editor](crates/dd_tui/src/draw.rs), [handle_key](crates/dd_tui/src/events.rs) and [save_note](crates/dd_tui/src/app.rs).

- [x] **12 · Keep focus visible in compact layouts.** At 60×16 the tree vanished while the footer still offered tree movement and Enter. Show the tree as a temporary drawer when focused, or move focus to the editor and advertise `Space e`. Derive Tab order and hints from the panes actually drawn. Test resizing across 79 and 80 columns with each pane focused. See [tree_layout_visible and cycle_pane](crates/dd_tui/src/app.rs) and [render_body](crates/dd_tui/src/draw.rs).

- [x] **13 · Scroll terminal lists with the selection.** With 36 files at 80×24, `Space f f` followed by 19 Down presses still showed rows 1–13 with no highlight. Enter opened row 20. Give the [finder, palette and vault picker](crates/dd_tui/src/draw.rs) a shared visible range based on available height, a position count and a clear empty state. The desktop [windowed helper](crates/dd_gpui/src/shell.rs) is a useful starting point. Test the last item, narrowing the query and resizing mid-search.

### Finding the right text

- [x] **14 · Honor explicit link paths.** With two notes titled Plan, the shared index resolved `b/Plan.md` to `a/Plan.md` in a test. [lookup_note](crates/dd_vault_core/src/index.rs) combines titles, paths and aliases under an unordered `LIMIT 1`. Prefer an exact path, resolve relative Markdown links from the source folder and offer a chooser for ambiguous short names. Verify the same result from the editor and preview after rebuilding the index.

- [x] **15 · Keep search stable during indexing.** During a rebuild of 1,002 notes a second SQLite reader saw as few as three file rows. [Index::rebuild](crates/dd_vault_core/src/index.rs) deletes and repopulates live tables across separate commits. Publish the rebuild in one transaction, retain the previous results on failure and distinguish **Indexing**, **No matches** and **Search unavailable**. Test an interrupted rebuild with a finder open in the other app. See [terminal finder_hits](crates/dd_tui/src/app.rs) and [desktop finder_hits](crates/dd_gpui/src/shell.rs), which both turn errors into empty results.

- [x] **16 · Make light themes readable.** Both [terminal](crates/dd_tui/src/highlight.rs) and [desktop](crates/dd_gpui/src/highlight.rs) highlighters force `base16-ocean.dark`. The terminal emitted `#C0C5CE` for ordinary text, about 1.73∶1 against the [White theme](crates/ldnddev_theme/tests/fixtures/omarchy/white/colors.toml) background. Use the selected foreground for prose and theme-aware syntax colors. Test normal text, links, code, caret and selection on White, Catppuccin Latte and a dark theme. Target at least 4.5∶1 for normal text.

## P2 · Polish the daily writing experience

- [x] **17 · Open content search at the match.** [search_content](crates/dd_vault_core/src/index.rs) returns a snippet without a location and silently falls back to filenames. Highlight the matched text, collapse snippet whitespace and label filename-only matches separately. In both [terminal](crates/dd_tui/src/app.rs) and [desktop](crates/dd_gpui/src/shell.rs) finders, Enter should reveal the matching passage even near the end of a long note. Ctrl+O should return to the starting position.

- [x] **18 · Keep the caret on screen.** With wrap off the [desktop renderer](crates/dd_gpui/src/editor_view.rs) clips the start of a line to the available width and drops the caret past it. The [terminal](crates/dd_tui/src/draw.rs) also lacks horizontal tracking. Pan horizontally and use display widths for [wrapping and hit testing](crates/dd_edit/src/lib.rs). Test a 200-column line, tabs, `東京`, emoji and combining accents with keyboard selection and mouse clicks.

- [x] **19 · Make save status trustworthy at a glance.** [Undo and redo](crates/dd_edit/src/lib.rs) always mark the note modified. Track the saved revision so undoing back to it clears the marker. Reserve space for mode and a clear unsaved indicator before shortening long paths in [terminal](crates/dd_tui/src/app.rs) and [desktop](crates/dd_gpui/src/git_ui.rs) titles. Verify save → edit → undo → quit needs no discard prompt.

- [x] **20 · Give the page back to the writer.** The disabled AI card occupies 22×3 cells over the terminal workspace and floats over the desktop preview. Move the off state into the palette or a compact footer hint. Leave `Space a i` available. Check that the end of a wide table and the last editor line remain readable with preview on and off. See [render_ai_overlay](crates/dd_tui/src/draw.rs) and [ai_float_card](crates/dd_gpui/src/shell.rs).

- [x] **21 · Make Settings fit and explain its actions.** At 60×16 the half-width terminal sheet cropped theme names. At 1152×720 the desktop shortcut row ran off the right edge. Use a full-width sheet on small screens, wrap key hints and pin **Save**, **Revert** and the destination while previewing a theme. Replace the internal visual-standard reference in [terminal help](crates/dd_tui/src/help.rs) and [desktop help](crates/dd_gpui/src/chrome.rs) with short task guides. Check both [terminal](crates/dd_tui/src/draw.rs) and [desktop](crates/dd_gpui/src/shell.rs) at the sizes above.

- [x] **22 · Complete desktop pointer support.** The [desktop shell](crates/dd_gpui/src/shell.rs) paints picker and finder rows as text and rejects normal pane clicks while a dialog is active. Give rows hover feedback, click selection and double-click activation. Add visible buttons for confirmation choices. Verify pointer-only use selects the same item as the keyboard and never edits the note behind a dialog.

## Verification and release checks

The existing root workspace passed 247 tests. The separate desktop workspace passed 61. The review used temporary vaults, terminal sessions at 120×34, 80×24, 60×16 and 80×14, and the desktop main window and Settings under headless Wayland. Additional tests ran against a temporary source copy. AI responses were scripted locally. Desktop close behavior, interrupted writes, live providers, remote Git sync and macOS still need hands-on verification.

Add regression cases beside [terminal tests](crates/dd_tui/src/tests.rs), [editor tests](crates/dd_edit/src/tests.rs), [core tests](crates/dd_vault_core/src/tests.rs) and the desktop module tests. Run both suites in CI because the root workspace excludes the desktop app.

```sh
cargo test --workspace --locked
cargo test --manifest-path crates/dd_gpui/Cargo.toml --locked --release
```
