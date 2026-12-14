//! AI card overlay: collapsed / chat / full, consent, streaming.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use dd_ai::{
    log_request, provider_ids_hint, start_completion, AiSettings, Delta, Error as AiError, Request,
    Task,
};
use dd_vault_core::parse_note;
use ratatui::layout::Rect;

use crate::app::{App, ConfirmKind, Leader, Modal, PromptKind};
use crate::toasts::ToastLevel;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiSize {
    #[default]
    Collapsed,
    Chat,
    Full,
}

#[derive(Clone, Debug)]
pub struct AiAnchor {
    pub vault: PathBuf,
    pub note: Option<String>,
    pub stamp: u64,
}

#[derive(Clone, Debug)]
pub struct HeldAi {
    pub text: String,
    pub anchor: AiAnchor,
}

#[derive(Clone, Debug)]
pub struct PendingAi {
    pub task: Task,
    pub prompt: String,
    pub replace: Option<(usize, usize)>,
    pub request: Request,
    pub anchor: AiAnchor,
}

pub struct AiState {
    pub size: AiSize,
    pub draft: String,
    pub draft_cursor: usize,
    pub transcript: Vec<String>,
    pub stream: String,
    pub scroll: u16,
    pub rx: Option<Receiver<Result<Delta, AiError>>>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub settings: AiSettings,
    pub scripted: Option<Vec<String>>,
    pub pending: Option<PendingAi>,
    pub held: Option<HeldAi>,
    pub area: Rect,
}

impl Default for AiState {
    fn default() -> Self {
        Self {
            size: AiSize::Collapsed,
            draft: String::new(),
            draft_cursor: 0,
            transcript: Vec::new(),
            stream: String::new(),
            scroll: 0,
            rx: None,
            cancel: None,
            settings: AiSettings::default(),
            scripted: None,
            pending: None,
            held: None,
            area: Rect::default(),
        }
    }
}

impl AiState {
    pub fn badge(&self) -> &'static str {
        if !self.settings.enabled {
            "off"
        } else {
            self.settings.provider_kind().badge()
        }
    }

    pub fn title(&self) -> String {
        let extra = if self.rx.is_some() { " …" } else { "" };
        format!(
            " AI {} · {}{extra} ",
            self.badge(),
            self.settings.resolved_model()
        )
    }

    pub fn expanded(&self) -> bool {
        self.size != AiSize::Collapsed
    }
}

impl App {
    pub fn load_ai_settings(&mut self) {
        if let Some(paths) = &self.paths {
            self.ai.settings = AiSettings::load(&paths.ldnddev_dir().join("config.toml"));
            self.ai.settings.keys_path = Some(paths.ai_keys_file());
        }
    }

    fn ensure_ai_keys_path(&mut self) {
        if self.ai.settings.keys_path.is_none() {
            if let Some(paths) = &self.paths {
                self.ai.settings.keys_path = Some(paths.ai_keys_file());
            }
        }
    }

    fn persist_ai_settings(&mut self) {
        self.ensure_ai_keys_path();
        let Some(paths) = &self.paths else {
            return;
        };
        if let Err(err) = self
            .ai
            .settings
            .save(&paths.ldnddev_dir().join("config.toml"))
        {
            self.push_toast(ToastLevel::Warning, err.to_string());
        }
    }

    pub fn cycle_ai_card(&mut self) {
        self.leader = Leader::None;
        self.ai.size = match self.ai.size {
            AiSize::Collapsed => AiSize::Chat,
            AiSize::Chat => AiSize::Full,
            AiSize::Full => AiSize::Collapsed,
        };
    }

    pub fn collapse_ai(&mut self) {
        self.ai.size = AiSize::Collapsed;
    }

    pub fn ai_enable(&mut self) {
        self.ensure_ai_keys_path();
        if self.ai.settings.needs_key() && !self.ai.settings.has_api_key() {
            self.prompt_ai_key(true);
            return;
        }
        self.ai.settings.enable_current();
        self.persist_ai_settings();
        self.push_toast(
            ToastLevel::Success,
            format!("AI on ({})", self.ai.settings.provider),
        );
        if self.ai.size == AiSize::Collapsed {
            self.cycle_ai_card();
        }
    }

    pub fn ai_disable(&mut self) {
        self.cancel_ai_stream();
        self.ai.settings.disable();
        self.persist_ai_settings();
        self.push_toast(ToastLevel::Info, "AI off");
    }

    pub fn prompt_ai_provider(&mut self) {
        let draft = self.ai.settings.provider.clone();
        let cursor = draft.chars().count();
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::AiProvider,
            draft,
            cursor,
        });
    }

    pub fn set_ai_provider(&mut self, name: &str) {
        self.ensure_ai_keys_path();
        match self.ai.settings.apply_provider(name) {
            Ok(info) => {
                if self.ai.settings.enabled {
                    self.ai.settings.enable_current();
                }
                self.persist_ai_settings();
                self.modal = None;
                if info.env_var.is_some() && !self.ai.settings.has_api_key() {
                    self.push_toast(
                        ToastLevel::Info,
                        format!("{} selected — paste an API key", info.label),
                    );
                    self.prompt_ai_key(self.ai.settings.enabled);
                    return;
                }
                let extra = if info.kind == dd_ai::Kind::Local {
                    " (local)"
                } else {
                    ""
                };
                self.push_toast(
                    ToastLevel::Success,
                    format!("AI provider: {}{extra}", info.id),
                );
            }
            Err(err) => {
                self.push_toast(
                    ToastLevel::Error,
                    format!("{err}. Try: {}", provider_ids_hint()),
                );
            }
        }
    }

    pub fn prompt_ai_key(&mut self, then_enable: bool) {
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::AiKey { then_enable },
            draft: String::new(),
            cursor: 0,
        });
    }

    pub fn submit_ai_key(&mut self, key: String, then_enable: bool) {
        self.ensure_ai_keys_path();
        let key = key.trim().to_string();
        if key.is_empty() {
            self.push_toast(ToastLevel::Warning, "Empty API key");
            return;
        }
        if !self.ai.settings.needs_key() {
            self.modal = None;
            self.push_toast(
                ToastLevel::Info,
                format!("{} does not use an API key", self.ai.settings.provider),
            );
            return;
        }
        match self.ai.settings.set_stored_key(&key) {
            Ok(()) => {
                self.modal = None;
                if then_enable {
                    self.ai.settings.enable_current();
                    self.persist_ai_settings();
                    if self.ai.size == AiSize::Collapsed {
                        self.cycle_ai_card();
                    }
                    self.push_toast(
                        ToastLevel::Success,
                        format!("AI on ({}) — key saved", self.ai.settings.provider),
                    );
                } else {
                    self.push_toast(
                        ToastLevel::Success,
                        format!("{} key saved", self.ai.settings.provider),
                    );
                }
            }
            Err(err) => self.push_toast(ToastLevel::Error, err.to_string()),
        }
    }

    pub fn prompt_ai_model(&mut self) {
        let draft = self.ai.settings.resolved_model();
        let cursor = draft.chars().count();
        self.modal = Some(Modal::Prompt {
            kind: PromptKind::AiModel,
            draft,
            cursor,
        });
    }

    pub fn submit_ai_model(&mut self, model: String) {
        let model = model.trim().to_string();
        if model.is_empty() {
            self.push_toast(ToastLevel::Warning, "Empty model id");
            return;
        }
        self.ai.settings.model = model.clone();
        self.persist_ai_settings();
        self.modal = None;
        self.push_toast(ToastLevel::Success, format!("AI model: {model}"));
    }

    pub fn cancel_ai_stream(&mut self) {
        if let Some(c) = &self.ai.cancel {
            c.store(true, Ordering::Relaxed);
        }
        self.ai.rx = None;
        self.ai.cancel = None;
        if !self.ai.stream.is_empty() {
            self.ai
                .transcript
                .push(format!("(cancelled) {}", self.ai.stream));
            self.ai.stream.clear();
        }
    }

    pub fn request_ai(&mut self, prompt: String, task: Option<Task>) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() && task != Some(Task::Summarize) {
            self.push_toast(ToastLevel::Warning, "Empty AI prompt");
            return;
        }
        if !self.ai.settings.is_allowed() && self.ai.scripted.is_none() {
            self.push_toast(
                ToastLevel::Warning,
                "AI is off. :ai on to enable the current provider",
            );
            return;
        }
        self.ensure_ai_keys_path();
        if self.ai.scripted.is_none()
            && self.ai.settings.needs_key()
            && !self.ai.settings.has_api_key()
        {
            self.push_toast(
                ToastLevel::Warning,
                "No API key. Paste one, or set the provider env var",
            );
            self.prompt_ai_key(false);
            return;
        }
        if self.ai.size == AiSize::Collapsed {
            self.cycle_ai_card();
        }
        let task = task.unwrap_or_else(|| {
            if self.editor.selected_text().is_some() {
                Task::Rewrite
            } else if prompt.is_empty() {
                Task::Summarize
            } else {
                Task::Draft
            }
        });
        let selection = self.editor.selected_text();
        let replace = self.editor.visual_highlight();
        let note = self.editor.text();
        let rel = self
            .editor
            .rel
            .clone()
            .unwrap_or_else(|| "(no note)".into());
        let hops = self.hop_snippets();
        let mut summary = format!(
            "Provider: {} ({})\nModel: {}\nTask: {}\nNote: {} ({} chars)",
            self.ai.settings.provider,
            self.ai.settings.provider_kind().badge(),
            self.ai.settings.resolved_model(),
            task.label(),
            rel,
            note.chars().count()
        );
        if let Some(sel) = &selection {
            summary.push_str(&format!("\nSelection: {} chars", sel.chars().count()));
        }
        if !hops.is_empty() {
            summary.push_str(&format!(
                "\nLinked notes: {}",
                hops.iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !prompt.is_empty() {
            summary.push_str(&format!("\nPrompt: {prompt}"));
        }
        let user = build_user_message(task, &prompt, &rel, &note, selection.as_deref(), &hops);
        let pending = PendingAi {
            task,
            prompt: prompt.clone(),
            replace,
            request: Request {
                system: "You are a writing assistant inside a markdown vault. Reply with markdown only, no preamble or fences around the whole reply.".into(),
                user,
                model: self.ai.settings.resolved_model(),
            },
            anchor: AiAnchor {
                vault: self
                    .vault
                    .as_ref()
                    .map(|vault| vault.root.clone())
                    .unwrap_or_default(),
                note: self.editor.rel.clone(),
                stamp: dd_vault_core::text_stamp(&note),
            },
        };
        self.ai.pending = Some(pending);
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::AiSend,
            message: format!("Send this to {}?\n\n{summary}", self.ai.settings.provider),
        });
    }

    fn hop_snippets(&self) -> Vec<(String, String)> {
        let Some(vault) = &self.vault else {
            return Vec::new();
        };
        let rel = self
            .editor
            .rel
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_default();
        let parsed = parse_note(&rel, &self.editor.text());
        let mut out = Vec::new();
        for link in parsed.links.iter().take(4) {
            let name = link.dst_raw.split('|').next().unwrap_or(&link.dst_raw);
            let name = name.split('#').next().unwrap_or(name).trim();
            if name.is_empty() {
                continue;
            }
            let Some(found) = self.tree.find_file(name) else {
                continue;
            };
            let Ok(body) = dd_vault_core::read_vault_text(&vault.root, &found, 2_000_000) else {
                continue;
            };
            let snippet: String = body.chars().take(1200).collect();
            out.push((name.to_string(), snippet));
        }
        out
    }

    pub fn start_pending_ai(&mut self) {
        let Some(pending) = self.ai.pending.take() else {
            return;
        };
        self.ai
            .transcript
            .push(format!("> {} ({})", pending.prompt, pending.task.label()));
        self.ai.stream.clear();
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = start_completion(
            &self.ai.settings,
            pending.request.clone(),
            self.ai.scripted.clone(),
            cancel.clone(),
        );
        self.ai.cancel = Some(cancel);
        self.ai.rx = Some(rx);
        self.ai.pending = Some(pending);
        if let Some(vault) = &self.vault {
            let task = self
                .ai
                .pending
                .as_ref()
                .map(|p| p.task.label())
                .unwrap_or("draft");
            let prompt = self
                .ai
                .pending
                .as_ref()
                .map(|p| p.prompt.as_str())
                .unwrap_or("");
            log_request(
                &vault.meta_dir,
                &self.ai.settings.provider,
                self.ai.settings.provider_kind().badge(),
                &self.ai.settings.resolved_model(),
                task,
                prompt,
            );
        }
    }

    pub fn poll_ai(&mut self) -> bool {
        let mut changed = false;
        loop {
            let recv = self.ai.rx.as_ref().map(|r| r.try_recv());
            match recv {
                Some(Ok(Ok(Delta::Text(t)))) => {
                    self.ai.stream.push_str(&t);
                    changed = true;
                }
                Some(Ok(Ok(Delta::Done))) => {
                    self.finish_ai_ok();
                    changed = true;
                    break;
                }
                Some(Ok(Err(err))) => {
                    self.ai.rx = None;
                    self.ai.cancel = None;
                    self.ai.pending = None;
                    self.ai.stream.clear();
                    self.push_toast(ToastLevel::Error, err.to_string());
                    changed = true;
                    break;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    if !self.ai.stream.is_empty() {
                        self.finish_ai_ok();
                    } else {
                        self.ai.rx = None;
                        self.ai.cancel = None;
                        self.ai.pending = None;
                    }
                    changed = true;
                    break;
                }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) | None => break,
            }
        }
        changed
    }

    fn finish_ai_ok(&mut self) {
        self.ai.rx = None;
        self.ai.cancel = None;
        let text = std::mem::take(&mut self.ai.stream);
        let pending = self.ai.pending.take();
        if text.is_empty() {
            return;
        }
        self.ai.transcript.push(text.clone());
        let Some(pending) = pending else {
            return;
        };
        let current_vault = self.vault.as_ref().map(|vault| vault.root.as_path());
        let current_note = self.editor.rel.as_deref();
        let same = dd_vault_core::ai_targets_current(
            &pending.anchor.vault,
            pending.anchor.note.as_deref(),
            pending.anchor.stamp,
            current_vault,
            current_note,
            &self.editor.text(),
        );
        if !same {
            self.ai.held = Some(HeldAi {
                text,
                anchor: pending.anchor,
            });
            self.show_ai_review();
            return;
        }
        match pending.replace {
            Some((start, end)) if pending.task == Task::Rewrite => {
                self.editor.replace_range(start, end, &text);
            }
            _ => {
                if !text.starts_with('\n') && self.editor.rel.is_some() {
                    self.editor.insert_snippet(&format!("\n{text}"));
                } else {
                    self.editor.insert_snippet(&text);
                }
            }
        }
        self.push_toast(ToastLevel::Success, "AI inserted");
    }

    pub fn handle_ai_key(&mut self, k: crossterm::event::KeyEvent) {
        use crossterm::event::KeyCode;
        if self.ai.rx.is_some() {
            if matches!(k.code, KeyCode::Esc) {
                self.cancel_ai_stream();
                self.push_toast(ToastLevel::Info, "AI cancelled");
            }
            return;
        }
        match k.code {
            KeyCode::Esc => self.collapse_ai(),
            KeyCode::Tab => self.cycle_ai_card(),
            KeyCode::Enter => {
                let draft = std::mem::take(&mut self.ai.draft);
                self.ai.draft_cursor = 0;
                self.request_ai(draft, None);
            }
            KeyCode::Backspace => {
                dd_edit::line_backspace(&mut self.ai.draft, &mut self.ai.draft_cursor);
            }
            KeyCode::Delete => {
                dd_edit::line_delete(&mut self.ai.draft, &mut self.ai.draft_cursor);
            }
            KeyCode::Left => dd_edit::line_left(&mut self.ai.draft_cursor),
            KeyCode::Right => {
                dd_edit::line_right(&self.ai.draft, &mut self.ai.draft_cursor);
            }
            KeyCode::Home => dd_edit::line_home(&mut self.ai.draft_cursor),
            KeyCode::End => dd_edit::line_end(&self.ai.draft, &mut self.ai.draft_cursor),
            KeyCode::Up => self.ai.scroll = self.ai.scroll.saturating_sub(1),
            KeyCode::Down => self.ai.scroll = self.ai.scroll.saturating_add(1),
            KeyCode::Char(c)
                if !k
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL)
                    && !c.is_control() =>
            {
                dd_edit::line_insert(&mut self.ai.draft, &mut self.ai.draft_cursor, c);
            }
            _ => {}
        }
    }
}

fn build_user_message(
    task: Task,
    prompt: &str,
    rel: &str,
    note: &str,
    selection: Option<&str>,
    hops: &[(String, String)],
) -> String {
    let note_cap: String = note.chars().take(24_000).collect();
    let mut s = format!("# Task: {}\n", task.label());
    if !prompt.is_empty() {
        s.push_str("\n## Prompt\n");
        s.push_str(prompt);
        s.push('\n');
    }
    s.push_str(&format!("\n## Current note ({rel})\n{note_cap}\n"));
    if let Some(sel) = selection {
        s.push_str("\n## Selection\n");
        s.push_str(sel);
        s.push('\n');
    }
    if !hops.is_empty() {
        s.push_str("\n## Linked notes\n");
        for (name, body) in hops {
            s.push_str(&format!("### {name}\n{body}\n"));
        }
    }
    s
}
