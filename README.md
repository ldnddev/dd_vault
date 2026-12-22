# dd_vault

Keyboard-first, vim-flavored markdown vault. Two programs share one vault on disk: `dd_vault` in the terminal, and `dd_vault-gui` in a desktop window. Files on disk are the source of truth. Version 0.1.20. Linux and macOS. MIT.

The terminal app builds with Rust 1.82 or newer. The desktop window needs Rust 1.92 or newer, Vulkan (`libvulkan1` and a driver), and Wayland or X11. The tutorial screenshots are the terminal.

**Tutorial:** https://ldnddev.github.io/dd_vault/

```bash
curl -fsSL https://raw.githubusercontent.com/ldnddev/dd_vault/main/install.sh | bash
dd_vault init ~/Notes && dd_vault open ~/Notes
```

The installer asks whether to build the terminal app, the desktop window, or both. Enter selects the terminal app. `--tui`, `--gui`, and `--both` skip the question. `INSTALL_GUI=1` on the bash that runs the script is the same as `--both`.

`install.sh` builds with `cargo build --release --locked` and installs into `~/.local/bin` (`PREFIX` overrides the root). `--tui` installs `dd_vault`. `--gui` installs `dd_vault-gui`. `--both` installs both. On Linux it writes `dd_vault.desktop` and `dd_vault-gui.desktop` for the binaries present in that directory, both with `Icon=dd_vault`, and installs the shared hicolor icon. `./install.sh --uninstall` asks which of those to remove and leaves vaults and `~/.config/ldnddev` in place. See [docs/INSTALL.md](docs/INSTALL.md). With no arguments, `dd_vault` opens the last vault from `~/.config/ldnddev/vaults.toml`, or a picker. `dd_vault init [path]` on an empty folder creates `notes/`, `notes/daily/`, `notes/projects/`, `assets/`, `.gitignore`, and `.dd_vault-<name>/`. `dd_vault open <folder>` on a directory that already has Markdown outside `notes/` creates only `.dd_vault-<name>/`. `dd_vault --reindex [path]` rebuilds the search index and exits. `dd_vault --check <folder>` reports unresolved links, ambiguous names, and notes with no incoming link, and does not create folders.

## Desktop window

Choose the desktop window at the prompt, or run `./install.sh --gui` from a clone. `--both` installs it beside the terminal app.

`dd_vault-gui` uses the same keys, theme file, and `session.toml` as the terminal. F1 opens Settings: themes, fonts, colors, editor, window, AI, keymap, and help. `<Space>h` is zen, `<Space>z` hides the tree, `<Space>e` shows it. Drag a pane border to resize. The footer keeps F1 and quit. Transient messages are toasts above that footer.

## Using it

The screen is a 3-row header, the body, and a 1-row footer. Tab moves Tree, Notes, Preview. The tree lists one folder at a time. `j`/`k` move, `l` or Enter opens a folder, `h` goes back, Enter on a file opens it, and `a`/`r`/`d` create, rename, and delete. `/` filters names across the vault. A long name keeps its start and its extension.

The notes pane is a vim-style editor (normal, insert, visual, `:` commands) with word wrap, syntect highlighting, and undo. `y` / `yy` copy to the system clipboard. Ctrl+S saves. Ctrl+V pastes a clipboard image into `assets/` and inserts a markdown image. `gf` or Enter follows `[[wikilinks]]` and local markdown links. `gx`, Ctrl+Enter, and Ctrl+click open `http`, `https`, and `mailto` links in the default app.

Preview renders GitHub-flavored markdown in the process: headings, task lists, alerts, wikilinks, tables as a Unicode grid, and `mermaid` flowcharts, sequence diagrams, and pie charts as Unicode boxes. `<Space>p` shows or hides the preview pane. `<Space>P` opens a reading view of that preview. `<Space>z` focuses the note, `<Space>h` is zen, `<Space>e` brings the tree back. Drag the pane borders to resize.

`<Space><Space>` is the command palette. `<Space>ff` finds files, `<Space>sg` searches note text, `<Space>tg` searches tags. `<Space>bl` lists backlinks. `<Space>bm` opens the link map. `<Space>vv` switches vaults. `<Space>nd` or `:daily` opens `notes/daily/YYYY-MM-DD.md`, creating that folder the first time it is used. Pasting an image creates `assets/` the first time it is used. Reopening a vault restores the last note, caret, wrap, preview, splits, and zen or focus from `<vault>/.dd_vault-<name>/session.toml`.

## Links, tags, and the graph

`gf` or Enter follows `[[wikilinks]]` and local markdown links. `[[target|alias]]` and `[[target#Heading]]` work. An exact vault path wins, then a path relative to the current note, then a unique short name (file name, title, first heading, or alias). More than one short name opens a chooser. A partial path such as `[[dd-launcher/README]]` matches `projects/dd-launcher/README.md` when the suffix sits on whole folder names and only one note matches. `xdd-launcher/README.md` does not match `dd-launcher/README`. Matching is case-sensitive. `[[...]]` inside fenced or inline code is not a link. A missing note asks whether to create it and open it.

`<Space>bl` lists every note that links to the open note, with the line in the source. Wikilinks, markdown links, and `![[embeds]]` count. An ambiguous name is not listed under each candidate. `<Space>bm` shows the same idea as a tree: outgoing links, then backlinks. A heading, an empty section, or a missing target does not open a note. `<Space>g` draws a local link graph for the open note: links here on the left, links out on the right, and a diamond on notes linked both ways. Tab moves between notes, and Enter opens the selected note and re-centres the graph. `<Space>bm` stays the detailed list.

`<Space>tg` searches tags. An inline tag is indexed when its name contains a letter, so `#3d` stays and `#211` does not. Tags inside code are skipped. Frontmatter `tags` are always indexed, including a numeric value such as `123`. Set `frontmatter_tags_only = true` in the vault `config.toml` to ignore inline tags. The default is false.

In the desktop window, `<Space>g` draws every note and a line for each link between two notes. The layout pulls linked notes together and keeps folder neighbours loosely grouped. Nodes are 18 to 26 px across, sized by link count. Labels shorten to 28 characters and hide when they would collide. Hover or selection keeps the labels of that note and the notes linked to it, hides the rest, and lists the linked notes in a side panel. Zoom can show more labels. The view fits the window on open, after a filter change, and on `0`. Drag or `hjkl` pans. The wheel zooms around the pointer; `+`/`-` zoom around the centre. The lines move with the nodes. Drag a node to move and pin it; drag empty space to pan. A press that moves less than 4 px opens the note. Esc during a drag puts the node back. A pinned node shows a small square in its centre. Pins live in `<vault>/.dd_vault-<name>/graph-layout.toml` and are dropped when a note is moved or deleted. `0` fits the view. Shift+0 unpins every node, and asks first when pins exist. Tab and Shift+Tab select a node, arrows move it, Enter opens it, and P pins or unpins it. Hovering a node highlights its linked notes and lists them in a side panel. `f` cycles folders, `t` cycles tags, and Shift+L keeps the open note and the notes one link away. The filters combine, and a line is drawn only when both of its notes are still on screen. Tags are not drawn as extra hub nodes. Link health (`dd_vault --check`, or the Link health command) lists unresolved links, ambiguous names, and notes with no incoming link. A link to an existing file, such as a PNG, is not unresolved.

## Using dd_vault with Mimir

Open the clone with `dd_vault open <clone>`. The tree already has Markdown, so this adds only `.dd_vault-<name>/`. Mimir already gitignores that name. It does not add `notes/` or `assets/`. `:daily` creates `notes/daily` on first use. Pasting an image creates `assets/` on first use. Write a link as `[[projects/dd-airraid/README]]`, as a unique title, or as a unique suffix such as `[[dd-airraid/README]]`. The three `[[YYYY]]` placeholders in the GUI specs are ordinary text, so link health still reports them. To index only the frontmatter tags, set `frontmatter_tags_only = true` in `.dd_vault-<name>/config.toml` and reindex.

`:git status`, `:git pull`, `:git push`, and `:git commit` sync the vault when it has its own `.git`. Commit scans staged text for `ghp_`, `github_pat_`, `AKIA`, `sk-`, `xai-`, and `-----BEGIN` private keys, plus any `secret_patterns` in config. Overlapping pull conflicts keep your side and write `note.conflict-<timestamp>.md` beside it.

AI is off until `:ai on`. The default network provider is SpaceXAI (`grok-4.6`, `XAI_API_KEY`). `:ai provider openrouter` uses a key stored in `~/.config/ldnddev/ai.keys` (mode 0600). `:ai provider ollama` talks to `http://127.0.0.1:11434/v1`. Each request asks before sending the note.

Theme colors load from `dd_vault_theme.yml` in the working directory, then `~/.config/ldnddev/dd_vault_theme.yml`, then the built-in palette. F1 opens Settings, where themes and colors live with the rest of the options, and the sheet scrolls. Ctrl+Q quits.

## Safety

Vault reads and writes stay inside the vault root. A path with `..`, an absolute path, or a symlink whose target canonicalizes outside the vault is refused. Note open and save use `O_NOFOLLOW` on the final file. Git invocations override repo hooks, fsmonitor, clean and smudge filters, and credential helpers, clear repo aliases, and refuse `url.*.insteadOf` plus a custom upload-pack or receive-pack. Network AI base URLs must be `https` with no userinfo. Ollama must stay on loopback. Redirects that change scheme, host, or port are refused. Preview image decode is capped at 8192×8192 and 32 MiB.

Hard links inside the vault still look like ordinary files. A directory swapped for a symlink in the gap between the check and the write is not covered.

## Repository

```mermaid
flowchart TB
  subgraph root [dd_vault]
    cargo["Cargo.toml · Cargo.lock"]
    readme[README.md]
    license[LICENSE]
    install[install.sh]
    deny[deny.toml]
    themeFile[dd_vault_theme.yml]
    mainRs["src/main.rs"]
  end

  subgraph gh [.github/workflows]
    pages[pages.yml]
  end

  subgraph docsDir [docs]
    html[index.html]
    nojekyll[.nojekyll]
    subgraph shots [screenshots]
      shotReadme[README.md]
      shotFiles["01-install.jpg · 02-layout.jpg · 03-finder.jpg · 04-git.jpg · 05-ai.jpg · 06-help.jpg · 07-zen.jpg · 08-editor.jpg"]
    end
  end

  subgraph core [crates/dd_vault_core]
    coreLib[lib.rs]
    vault[vault.rs]
    fsOps[fs_ops.rs]
    gitMod[git.rs]
    index[index.rs]
    parse[parse.rs]
    session[session.rs]
    daily[daily.rs]
    registry[registry.rs]
    config[config.rs]
    paths[paths.rs]
    reindex[reindex.rs]
    skip[skip.rs]
    treeWalk[tree.rs]
    coreErr[error.rs]
    coreTests[tests.rs]
  end

  subgraph tui [crates/dd_tui]
    tuiLib[lib.rs]
    app[app.rs]
    events[events.rs]
    draw[draw.rs]
    treeUi[tree.rs]
    nav[nav.rs]
    gitUi[git.rs]
    aiUi[ai.rs]
    watch[watch.rs]
    images[images.rs]
    help[help.rs]
    highlight[highlight.rs]
    jump[jump.rs]
    openExt[open_ext.rs]
    palette[palette.rs]
    themeMod[theme.rs]
    busy[busy.rs]
    toasts[toasts.rs]
    tuiTests["tests.rs · snapshots/"]
  end

  subgraph gpui [crates/dd_gpui]
    guiBin["dd_vault-gui"]
    guiShell["shell.rs · chrome.rs"]
  end

  subgraph edit [crates/dd_edit]
    editLib["lib.rs · keys.rs · error.rs · tests.rs"]
  end

  subgraph render [crates/dd_render]
    renderLib[lib.rs]
    table[table.rs]
    mermaid[mermaid.rs]
    termImage[term_image.rs]
  end

  subgraph aiCrate [crates/dd_ai]
    aiLib[lib.rs]
  end

  subgraph themeCrate [crates/ldnddev_theme]
    themeLib["src/lib.rs · palette.rs · yaml.rs · rgb.rs · fields.rs · editor.rs · paths.rs"]
    themeTests[tests/theme.rs]
    themeLicense[LICENSE]
  end

  root --> gh
  root --> docsDir
  root --> core
  root --> tui
  root --> gpui
  root --> edit
  root --> render
  root --> aiCrate
  root --> themeCrate
```

## App

```mermaid
flowchart TB
  cli["src/main.rs<br/>init · open · --reindex"]
  registry["Registry\n~/.config/ldnddev/vaults.toml"]
  tuiRun["dd_tui::run"]

  subgraph chrome [dd_tui]
    appState[app.rs]
    eventsMod[events.rs]
    drawMod[draw.rs]
    treeMod[tree.rs]
    navMod[nav.rs]
    watchMod[watch.rs]
    gitUiMod[git.rs]
    aiUiMod[ai.rs]
    imagesMod[images.rs]
    themeLoad[theme.rs]
  end

  editor["dd_edit\nrope buffer · modes · wrap · undo"]
  preview["dd_render\ncomrak AST to ratatui Text"]
  tables[table.rs]
  diagrams[mermaid.rs]
  pixels[term_image.rs]
  ai["dd_ai\nSpaceXAI · OpenRouter · Ollama · CLI"]
  theme["ldnddev_theme\ndd_vault_theme.yml"]

  subgraph vaultCore [dd_vault_core]
    vaultMod["Vault · init/open"]
    confine["fs_ops\nconfined_path · O_NOFOLLOW"]
    gitCore["git\nhardened CLI"]
    search["index\nSQLite + FTS5"]
    notes["parse · daily · session"]
  end

  disk["vault directory\nnotes · assets · .git"]
  meta[".dd_vault-name\nconfig · session · index.db · logs"]

  cli --> registry
  cli --> vaultMod
  cli --> tuiRun
  tuiRun --> appState
  appState --> eventsMod
  appState --> drawMod
  appState --> treeMod
  appState --> navMod
  appState --> watchMod
  appState --> gitUiMod
  appState --> aiUiMod
  appState --> imagesMod
  appState --> editor
  appState --> preview
  themeLoad --> theme
  drawMod --> theme
  preview --> tables
  preview --> diagrams
  preview --> pixels
  aiUiMod --> ai
  gitUiMod --> gitCore
  navMod --> confine
  imagesMod --> confine
  treeMod --> vaultMod
  watchMod --> search
  editor --> confine
  vaultMod --> disk
  vaultMod --> meta
  confine --> disk
  gitCore --> disk
  search --> meta
  notes --> disk
  notes --> meta
```

`dd_tui` owns the screen and input. `dd_edit` owns the buffer and does not touch the clipboard or the vault. `dd_render` turns markdown into ratatui text and does not read the disk. `dd_ai` talks to a provider. `dd_vault_core` owns the vault path, git, and the rebuildable index. `ldnddev_theme` loads the shared YAML theme. The root binary is the CLI only.

## Checks

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

`deny.toml` is the `cargo deny` policy. GitHub Pages publishes `docs/` from `.github/workflows/pages.yml`.
