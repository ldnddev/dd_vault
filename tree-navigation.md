# File tree navigation

**Chosen direction — Option A with overlay expansion.** In both apps, folders expand in place and the focused tree temporarily covers the left edge of the editor and preview. Single-click selects a file. Double-click or Enter opens it. The tree automatically reveals notes opened through wikilinks, search or the file finder. Plan only.

## The task to make easy

You are editing `notes/projects/Atlas/Plan.md`. You want to check `notes/projects/Beacon/Plan.md` and get back to Atlas. Can you see which Plan is open, find the other one, and return without losing your place? You should also be able to look around without disturbing an unfinished note.

## What gets in the way today

- A triangle suggests a folder will expand. Opening it replaces every row in the panel. Its siblings disappear, and the first selected row is `..`. Pressing Enter again takes you straight back out.
- Going up reselects the folder you left, but entering it again starts at the top. Opening a note through a link or the finder also changes the folder being browsed.
- The tree has a selection, but the open note has no independent marker. In the terminal the selection highlight disappears when you return to writing.
- The `/` filter searches the whole vault. While typing, Up and Down move the text cursor and Enter keeps the filter. Choosing a result takes another step. Two files named `Plan.md` can be difficult to tell apart in a narrow panel.

## Options considered

| Option | How the Atlas → Beacon task works | Best fit | Cost |
| --- | --- | --- | --- |
| **A. Expand folders in place** | Expand Beacon below Atlas. Both Plan files can stay visible under their parents. | Moving between related folders and learning a vault's structure | Expanded branches take vertical space. Deep nesting leaves less room for names. |
| **B. Improve the one-folder view** | Use the path bar or Left to go up to projects. Enter Beacon. Returning to Atlas restores its last row and scroll position. | Deep paths, small terminals, working in one folder for long stretches | Siblings still disappear when you enter a folder. |
| **C. Expand in place with optional folder focus** | Browse as in A, then choose **Focus on projects** to temporarily hide everything outside it. **Show whole vault** restores the previous view. | Large vaults where people alternate between browsing and sustained project work | Adds a second scope to understand, indicate and exit. The existing Focus command already means hiding the tree. |

### Same vault, different views

~~~text
A · Expand in place       B · One folder            C · Focus on projects
Vault                     … / projects / Atlas      projects   [Show all]
  ▸ assets/                 ↑ projects/               ▾ Atlas/
  ▾ notes/                ● Plan.md                   ● Plan.md
    ▸ daily/                Review.md                   Review.md
    ▾ projects/                                       ▾ Beacon/
      ▾ Atlas/                                        › Plan.md
      ● Plan.md
        Review.md
      ▾ Beacon/
      › Plan.md
~~~

`●` marks the note open in the editor. `›` marks the row you are browsing. In B, you must go up one level before you can see Beacon.

## First version

Use the same navigation rules at every depth. Restore previously expanded branches when available. Otherwise expand the path to the last note, or `notes/` for a fresh vault. Offer **Collapse all** and **Reveal current note** in the command palette and the desktop tree header.

### Overlay expansion on focus

**Widen once when the tree gains focus, then hold that width.** Moving between rows of different lengths keeps the tree edge steady. Returning to the editor or preview removes the overlay and reveals the original view.

~~~text
Writing · 30 columns           Browsing · 48 columns
▾ notes/                       ▾ notes/
  ▾ projects/                    ▾ projects/
    ▾ Atlas/                       ▾ Atlas/
      Release ch…final.md            Release checklist - final.md
~~~

Both apps already calculate the tree width in text columns and support a draggable divider. Use the existing automatic or manually saved width as the resting width. For browsing, aim for **40% of the workspace**, rounded to whole columns and capped at 56. Leave at least 48 columns of the editor visible when growing automatically. Never shrink a wider manual setting on focus. These are starting values to test.

| Workspace | Resting width with current defaults | Proposed focused width | Editor still visible |
| --- | ---: | ---: | ---: |
| 80 columns | 20 | 32 | 48 |
| 120 columns | 30 | 48 | 72 |
| 160 columns | 32 | 56 | 104 |

**How the extra space should work**

- **Keep the editor and preview in place.** At 120 columns the tree covers 18 extra columns while focused. The editor retains its 90-column layout, with 72 columns still visible. Preserve line wrapping, the caret, selection and scroll positions. Draw tree prompts and confirmations above the overlay.
- **Trigger on deliberate focus.** Tab, `Space e` or a click inside the tree widens it. Hover and wheel scrolling alone leave focus and width unchanged. Resolve the initial click against the row under the pointer before expanding. Keep the expanded area interactive so clicks cannot reach the note underneath.
- **Hold steady while navigating.** Expanding folders, filtering, scrolling or opening a tree prompt leaves the width alone. Esc in the filter or a prompt returns to the wide tree. Esc from the tree returns to the previous pane. A successful file open, Tab away or a click in the exposed editor or preview dismisses the overlay. A canceled or failed open keeps the tree wide.
- **Respect manual sizing.** Dragging the divider sets the resting width and suspends automatic growth for that visit. Save only the deliberate resize in `tree_split`. Recalculate the temporary width on the next visit or window resize. Offer **Widen tree on focus** in Window settings for users who prefer a fixed split.
- **Handle small windows and long paths.** Below 80 columns use the temporary drawer described below. Keep hidden panes hidden until explicitly requested. When a name still exceeds the available space, preserve indentation, the filename ending and extension. Offer the full path on demand.

The existing sizing points are [terminal layout](crates/dd_tui/src/draw.rs#L231) and [desktop column and pixel sizing](crates/dd_gpui/src/chrome.rs#L77). Use the same width rules in both apps. Desktop should convert columns using the active font. Keep the resting layout separate from the temporary drawing and pointer bounds.

### Keyboard and pointer behavior

| Intent | Keyboard with tree focused | Mouse or trackpad |
| --- | --- | --- |
| Browse without opening | ↑/↓ or `k`/`j` move one visible row. Page Up/Down move one screen. Home/End or `g`/`G` go to either end. | Single-click a name to select it. Scrolling moves the view without taking focus from the editor. |
| Expand or descend | → or `l` expands a closed folder. Repeat to select its first child. | Click the triangle once to toggle. Give the triangle a generous hit area. |
| Collapse or go up | ← or `h` collapses an expanded folder. From a file or closed folder it selects the parent. | Click the parent triangle to collapse its branch. |
| Activate | Enter toggles a folder or opens a file and focuses the editor. | Double-click a name for the same action. A double-click on the triangle toggles only once. |
| Move a file (proposed) | Select the file, press `m`, find the destination folder and press Enter. | Choose **Move to…** from the file menu in either app, or drag onto a folder on desktop. |
| Return to browsing | In Normal mode, `Space e` always shows and focuses the tree. Press it again in the tree to return to the editor. Keep Tab cycling visible panes. | Click the panel, or use a visible **Files** button when it is hidden. |

**Selection and opening are separate actions in both apps.** The terminal emphasizes keyboard navigation with full mouse support. The desktop emphasizes pointer navigation with the same keyboard shortcuts. A writer can click once to widen the tree, read the full name or select a rename target without changing the note, preview or jump history. Only opening a different file can trigger an unsaved-changes prompt during browsing.

**Keep the first click responsive.** Highlight the row immediately and keep it under the pointer as the overlay widens. Count a double-click only when both clicks land on the same entry and the same part of the row. Allow slight pointer movement. If a refresh puts a different file under the pointer, the second click selects it without opening it.

### Keep your place

- Show a full-row highlight for keyboard focus and a persistent marker for the open note. If both point to one row, show both. A collapsed folder containing the open note gets a small marker. Hover alone never changes selection.
- Opening a file from the tree keeps its row in place. A canceled or failed open preserves the previous note, edits, selection and scroll position. Keep Ctrl+O and Ctrl+I for note history.
- Remember expanded folders, selected path and first visible path per vault. Restore by path so a new file above the selection cannot silently change the target. After a rename, follow the renamed branch. After removal, select the nearest surviving parent. Ignore stale session entries.
- When the panel is too narrow, shorten the middle of names, preserve the extension and show the selected path on demand. Below the existing 80-column threshold, use a temporary tree over the editor. Esc returns to the prior pane. Opening a file dismisses the temporary tree. Never send keys to a hidden panel.

### Follow notes opened through wikilinks, search and the file finder

Apply the same behavior to wikilinks in the editor or preview, content search (`Space s g`), tag search (`Space t g`), the file finder (`Space f f`) and files opened from the tree filter (`/`).

**After the note opens successfully**, expand its parent folders, select the file and move the open-note marker to it. Keep other branches expanded and scroll only enough to bring the row into view. Keep focus on the note. Leave the tree at its resting width or, if hidden, reveal the destination the next time the user shows it.

Moving through search results never expands folders or moves the open-note marker. Canceling a search or failing to open a result leaves the previous browsing position intact. Use the opened file’s vault-relative path so duplicate filenames resolve to the correct row.

### Find a note without losing the branch

Press `/` to show a labeled **Filter vault** field. Keep the existing vault-wide scope. Match names and path fragments. Show the filename first and enough of the parent path to distinguish duplicates. Use the same rule in both apps.

~~~text
Filter vault   plan     2 results
  Plan.md   Atlas/
› Plan.md   Beacon/
↑↓ Move   Enter Open   Esc Back
~~~

Up and Down move through results while letters continue editing the query. Enter opens the highlighted file or reveals a folder in the tree. Esc restores the exact pre-filter selection, expansion and scroll position. With no matches, show **No matching files or folders · Esc to return**. Keep `Space f f` for the separate file finder.

### Make file actions predictable

With several folders expanded, there is no single current folder. Make the target explicit. `a` creates **inside** a selected folder or **beside** a selected file. Select the vault root to create at the top level. Show the destination in the prompt before accepting a name. Keep `r` and `d` scoped to the selected path, protect the vault root and show the full path before deletion. While typing a filter, these letters belong to the query.

### Move files between folders (proposal)

Use **Move to…** in both apps and add **drag-and-drop** on desktop. Dragging is quick when both folders are visible. The searchable picker reaches a distant folder without expanding branches or scrolling through the vault. Start with one file at a time inside the current vault.

#### Move to… in the terminal and desktop

1. Select a file and press `m` while the tree has focus. Also offer **Move to…** in the command palette and on right-click. Right-click selects the file under the pointer before showing its menu. While typing a filter, `m` remains a letter.
2. Type part of a folder name or path. List folders only, including the vault root. Show full vault-relative paths so identical names are distinguishable. Keep the original tree in place behind the picker.
3. Use ↑/↓ or click to choose a destination. Show the resulting path before committing. Enter or **Move here** starts the link check described below. Esc or **Cancel** restores the original selection and scroll position.

~~~text
Move Review.md
From    notes/projects/Atlas/
Find    bea
      › notes/projects/Beacon/
        notes/archive/Beacon/

To      notes/projects/Beacon/Review.md
        [Move here]  [Cancel]
~~~

#### Desktop drag-and-drop

- Press on a file row. Begin dragging only after deliberate movement. Keep the overlay wide and the source row stable. A drag must never count as a double-click or divider resize.
- Show the filename beside the pointer and highlight the destination folder or vault root. Show its full path. Hover briefly to expand a closed folder and scroll near the panel edges.
- Release on a valid folder to start the same link check as **Move to…**. Esc, dropping outside the tree or dropping on a file cancels. Restore branches opened only for a canceled drag. A click on a folder triangle still toggles it once.

#### Automatically update links on move

**Update affected links by default in both apps.** Use the final destination, including any new filename chosen to resolve a collision. If no links need attention, complete the move immediately. Otherwise show a short summary before writing anything.

~~~text
Move Review.md to notes/projects/Beacon/
Update 4 links in 3 notes

[Move and update links]  [Review changes]  [Cancel]
~~~

**Review changes** groups edits by note and shows each old and new destination side by side or stacked on narrow screens. Users can apply the whole move from there or cancel without changing any files.

| Example when moving `Review.md` from Atlas to Beacon | Expected result |
| --- | --- |
| Another note contains `[[notes/projects/Atlas/Review#Budget\|Costs]]` | Change the path to `notes/projects/Beacon/Review` and preserve the heading and display text. |
| A note in Atlas contains `[Review](Review.md#budget)` | Update it to `[Review](../Beacon/Review.md#budget)`. |
| The moving note contains `![Chart](chart.png)` and the image stays in Atlas | Update it to `![Chart](../Atlas/chart.png)`. |
| `[[Review]]` still resolves uniquely to the same note | Leave it unchanged. |

- **Preserve the intended target.** Check incoming links across the vault and outgoing links inside the moving note. Use the [link parser](crates/dd_vault_core/src/parse.rs) and [vault index](crates/dd_vault_core/src/index.rs) to compare destinations before and after the move. Change only the destination text of affected local links and embeds. Preserve labels, aliases, headings, formatting and unrelated content. Skip external URLs and examples in inline or fenced code.
- **Flag uncertainty.** If a target is ambiguous, show the source note and candidate paths for review. Never guess. If the index is incomplete, check the current files before reporting a clean result. Identify anything that could not be verified and offer retry or cancel.
- **Protect unsaved work.** Recheck file versions before writing. Apply corresponding link changes to any open draft without saving unrelated edits. If the draft or disk changed and the proposed edits no longer match, pause and rebuild the preview.
- **Make the move reversible.** Stage the move and link edits together. On failure, roll back completed steps and report any files still needing recovery. **Undo move** restores the old path and reverses the link edits together. If a later edit conflicts, stop before overwriting it.

#### Shared safeguards and feedback

- **Prevent overwrites.** Recheck the source and destination at commit time. Reject paths outside the vault, protected metadata and invalid targets. Treat the current parent as a no-op. If the name exists, offer **Rename and move**, **Choose another folder** or **Cancel**. Never replace the existing file.
- **Protect the draft.** If the moved file is open, keep unsaved text, undo history, caret and scroll in memory. The next save must go to the new path. Moving another file keeps the current note open.
- **Show the result.** Expand the destination, select the moved file and keep tree focus. Update session paths, jump history, search, preview and Git status. Show **Moved Review.md to Beacon · Updated 4 links in 3 notes** with **Undo move** available from the message and palette. Undo must verify the same file is still there and the original path is free. Keep editor undo separate.
- **Handle failure.** Keep the file at its source if the move fails. Preserve selection and edits, explain the cause and let the user choose a different folder.

Both interfaces should share one move operation in [vault file operations](crates/dd_vault_core/src/fs_ops.rs). The current rename operation accepts only a new filename in the same folder. Keep that validation and pass the destination folder separately. Coordinate the [terminal tree](crates/dd_tui/src/tree.rs) and [desktop shell](crates/dd_gpui/src/shell.rs) with file watching so the app recognizes its own move.

## How to verify the design

1. **Verify the overlay.** Browse five nested folders and a folder containing 200 notes alongside a long wrapped note. Use both keyboard and pointer. Check that similar filenames are distinguishable and the note and preview stay in place throughout.
2. **Prove the shared behavior.** The [vault walker](crates/dd_vault_core/src/tree.rs) already builds nested folders. Plan expansion, selection, filtering and restoration in [TreeState](crates/dd_vault_core/src/tree_state.rs) and [Session](crates/dd_vault_core/src/session.rs). Keep older sessions readable. Reuse the existing vault boundaries and file exclusions.
3. **Check both interfaces.** Verify [terminal input](crates/dd_tui/src/events.rs), [terminal drawing](crates/dd_tui/src/draw.rs) and the [desktop shell](crates/dd_gpui/src/shell.rs) against the same scenarios. Update the footer, Help, palette and tutorial together when the behavior is approved.

| Trial | What success looks like |
| --- | --- |
| Switch Atlas → Beacon → Atlas | Both projects remain expanded. The open note is identifiable even when browsing another row. Ctrl+O returns to the original caret. |
| Follow a wikilink from Atlas to a note inside collapsed Beacon | Beacon expands and the destination is highlighted. Atlas stays expanded. The tree stays at its resting width and the note keeps focus. |
| Browse results for `Plan.md` and open Beacon’s copy through content search, tag search or the file finder | Browsing leaves Atlas in place. Opening Beacon’s copy reveals and highlights the correct row, keeps Atlas expanded and focuses the note. |
| Follow a wikilink or open a search result with the tree hidden | The tree stays hidden. Showing it reveals the destination without another navigation step. |
| Cancel a wikilink or search result open at the unsaved-changes prompt | The current draft, expanded branches, selection and scroll position are unchanged. |
| With unsaved edits in Atlas, single-click Beacon’s Plan | The tree widens and selects Beacon’s Plan. Atlas keeps the open-note marker, edits and preview. No prompt appears. |
| Double-click a file from the resting tree, then repeat using arrow keys and Enter | Both routes request the same open exactly once. Canceling an unsaved-changes prompt leaves the selected file visible in the wide tree. |
| Click a folder triangle twice quickly | The folder toggles once and the editor stays unchanged. |
| Filter for `plan`, then cancel | The two results can be distinguished before opening. One Esc restores the previous view. |
| Scroll a long directory while writing | The list stays where you scroll it. The next typed character still goes into the note. |
| Focus the tree at 120 columns and browse long and short names | The default tree widens from 30 to 48 columns once. The divider stays still until focus leaves. Returning restores 30 columns and the original editor view. |
| Click a row in the extra 18 columns, then press Esc | The tree handles the click. The note underneath receives no click. Esc reveals the same text, caret and scroll position. |
| Drag to 36 columns, browse again and reopen the vault | The resting width remains 36. A temporary expansion never overwrites the saved split. Turning off widening leaves the divider fixed. |
| Create in a collapsed folder | The prompt names that folder. On success it expands and reveals the new entry. |
| Move `Review.md` from Atlas to Beacon using `m`, the mouse menu and desktop drag-and-drop in separate trials | Each route moves exactly one file, selects the same destination and offers Undo move. |
| Move an open, unsaved file, save it and restart | Edits survive, the new path reopens and the old file is never recreated. |
| Review a move with incoming wikilinks and outgoing image links, then cancel | The preview identifies each affected note. Cancel leaves all files and drafts unchanged. |
| Apply the move, follow the updated links, then choose Undo move | Each link still reaches its original target. Undo restores the old path and link text together. |
| Modify a referring note after review or simulate a failed write | The app protects newer edits, reports the conflict or failure and avoids leaving a partially updated vault. |
| Move Atlas’s `Plan.md` into Beacon where `Plan.md` already exists | Both originals survive. Cancel changes nothing. Rename and move requires an unused name. |
| Drag over a closed folder, then press Esc | No file opens or moves. The tree returns to its prior expansion and scroll position. |
| Resize through 80 columns and reopen the vault | Focus stays visible, the selected file remains identifiable and restored branches still exist. |

