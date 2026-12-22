//! Command palette (`<Space><Space>`).

use crate::app::{App, Leader, Modal, PaletteItem};
use crate::toasts::ToastLevel;
use dd_edit::GitOp;

pub const PALETTE_ITEMS: &[PaletteItem] = &[
    PaletteItem {
        id: "save",
        label: "Save note",
        keys: ":w  Ctrl+S",
    },
    PaletteItem {
        id: "quit",
        label: "Quit",
        keys: ":q  Ctrl+Q",
    },
    PaletteItem {
        id: "help",
        label: "Help",
        keys: "F1  :help",
    },
    PaletteItem {
        id: "theme",
        label: "Settings",
        keys: "F1",
    },
    PaletteItem {
        id: "preview",
        label: "Toggle preview",
        keys: "<Space>p",
    },
    PaletteItem {
        id: "files",
        label: "File finder",
        keys: "<Space>ff",
    },
    PaletteItem {
        id: "content",
        label: "Content search",
        keys: "<Space>sg",
    },
    PaletteItem {
        id: "tags",
        label: "Tag search",
        keys: "<Space>tg",
    },
    PaletteItem {
        id: "backlinks",
        label: "Backlinks",
        keys: "<Space>bl",
    },
    PaletteItem {
        id: "health",
        label: "Link health",
        keys: "",
    },
    PaletteItem {
        id: "link-map",
        label: "Link map",
        keys: "<Space>bm",
    },
    PaletteItem {
        id: "local-graph",
        label: "Local link graph",
        keys: "<Space>g",
    },
    PaletteItem {
        id: "vault",
        label: "Vault picker",
        keys: "<Space>vv",
    },
    PaletteItem {
        id: "daily",
        label: "Open today's daily note",
        keys: ":daily  <Space>nd",
    },
    PaletteItem {
        id: "jump-back",
        label: "Jump back",
        keys: "Ctrl+O",
    },
    PaletteItem {
        id: "jump-forward",
        label: "Jump forward",
        keys: "Ctrl+I",
    },
    PaletteItem {
        id: "follow",
        label: "Follow link under caret",
        keys: "gf  Enter",
    },
    PaletteItem {
        id: "ai",
        label: "Toggle AI card",
        keys: "<Space>ai  :ai",
    },
    PaletteItem {
        id: "ai-on",
        label: "Enable AI provider",
        keys: ":ai on",
    },
    PaletteItem {
        id: "ai-off",
        label: "Disable AI",
        keys: ":ai off",
    },
    PaletteItem {
        id: "ai-openrouter",
        label: "Use OpenRouter",
        keys: ":ai provider openrouter",
    },
    PaletteItem {
        id: "ai-ollama",
        label: "Use local Ollama",
        keys: ":ai provider ollama",
    },
    PaletteItem {
        id: "ai-spacexai",
        label: "Use SpaceXAI",
        keys: ":ai provider spacexai",
    },
    PaletteItem {
        id: "ai-key",
        label: "Set AI API key",
        keys: ":ai key",
    },
    PaletteItem {
        id: "ai-model",
        label: "Set AI model",
        keys: ":ai model",
    },
    PaletteItem {
        id: "focus",
        label: "Focus mode (hide tree)",
        keys: "<Space>z",
    },
    PaletteItem {
        id: "zen",
        label: "Zen (editor only)",
        keys: "<Space>h",
    },
    PaletteItem {
        id: "explore",
        label: "Toggle tree",
        keys: "<Space>e",
    },
    PaletteItem {
        id: "collapse",
        label: "Collapse all folders",
        keys: "",
    },
    PaletteItem {
        id: "reveal",
        label: "Reveal current note",
        keys: "",
    },
    PaletteItem {
        id: "move",
        label: "Move to…",
        keys: "m",
    },
    PaletteItem {
        id: "undo-move",
        label: "Undo move",
        keys: "",
    },
    PaletteItem {
        id: "new",
        label: "New file in tree",
        keys: "a",
    },
    PaletteItem {
        id: "git-status",
        label: "Git status",
        keys: ":git",
    },
    PaletteItem {
        id: "git-commit",
        label: "Git commit",
        keys: ":git commit",
    },
    PaletteItem {
        id: "git-pull",
        label: "Git pull",
        keys: ":git pull",
    },
    PaletteItem {
        id: "git-push",
        label: "Git push",
        keys: ":git push  (commit if dirty, then push)",
    },
];

pub fn filter_palette(query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return PALETTE_ITEMS.to_vec();
    }
    let mut hits: Vec<(usize, PaletteItem)> = PALETTE_ITEMS
        .iter()
        .filter_map(|item| {
            let blob = format!("{} {} {}", item.label, item.keys, item.id).to_lowercase();
            if blob.contains(&q) {
                let rank = if item.label.to_lowercase().starts_with(&q) {
                    0
                } else if item.id.contains(&q) {
                    1
                } else {
                    2
                };
                Some((rank, *item))
            } else {
                None
            }
        })
        .collect();
    hits.sort_by_key(|(r, item)| (*r, item.label));
    hits.into_iter().map(|(_, i)| i).collect()
}

impl App {
    pub fn open_palette(&mut self) {
        self.leader = Leader::None;
        self.modal = Some(Modal::Palette {
            query: String::new(),
            cursor: 0,
            selected: 0,
            items: PALETTE_ITEMS.to_vec(),
        });
    }

    pub fn refresh_palette(&mut self) {
        let Some(Modal::Palette { query, .. }) = &self.modal else {
            return;
        };
        let items = filter_palette(query);
        if let Some(Modal::Palette {
            selected,
            items: slot,
            ..
        }) = &mut self.modal
        {
            *slot = items;
            *selected = (*selected).min(slot.len().saturating_sub(1));
        }
    }

    pub fn activate_palette(&mut self) {
        let Some(Modal::Palette {
            selected, items, ..
        }) = &self.modal
        else {
            return;
        };
        let Some(item) = items.get(*selected).copied() else {
            self.modal = None;
            return;
        };
        self.modal = None;
        match item.id {
            "save" => {
                self.save_note();
            }
            "quit" => self.request_quit(false),
            "help" => self.show_settings_help(),
            "theme" => self.open_theme_ui(),
            "preview" => self.toggle_preview(),
            "files" => self.open_finder(crate::app::FinderKind::Files),
            "content" => self.open_finder(crate::app::FinderKind::Content),
            "tags" => self.open_finder(crate::app::FinderKind::Tags),
            "backlinks" => self.open_finder(crate::app::FinderKind::Backlinks),
            "health" => self.open_finder(crate::app::FinderKind::Health),
            "link-map" => self.open_finder(crate::app::FinderKind::LinkMap),
            "local-graph" => self.open_local_graph(),
            "vault" => self.open_picker(),
            "daily" => self.open_daily(),
            "jump-back" => self.jump_back(),
            "jump-forward" => self.jump_forward(),
            "follow" => self.follow_link(true),
            "ai" => self.cycle_ai_card(),
            "ai-on" => self.ai_enable(),
            "ai-off" => self.ai_disable(),
            "ai-openrouter" => self.set_ai_provider("openrouter"),
            "ai-ollama" => self.set_ai_provider("ollama"),
            "ai-spacexai" => self.set_ai_provider("spacexai"),
            "ai-key" => self.prompt_ai_key(false),
            "ai-model" => self.prompt_ai_model(),
            "focus" => self.toggle_focus(),
            "zen" => self.toggle_zen(),
            "explore" => self.toggle_explore(),
            "collapse" => self.collapse_tree(),
            "reveal" => self.reveal_current_note(),
            "move" => self.begin_move(),
            "undo-move" => self.undo_last_move(),
            "new" => self.begin_new_entry(),
            "git-status" => self.handle_git(GitOp::Status),
            "git-commit" => self.handle_git(GitOp::Commit),
            "git-pull" => self.handle_git(GitOp::Pull),
            "git-push" => self.handle_git(GitOp::Push),
            other => self.push_toast(ToastLevel::Warning, format!("Unknown command: {other}")),
        }
    }

    pub fn open_daily(&mut self) {
        self.leader = Leader::None;
        self.offer_daily();
    }
}
