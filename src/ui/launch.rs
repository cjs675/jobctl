//! Collect a draft locally. Only a reviewed, explicitly confirmed draft reaches the daemon.
use super::Client;
use crate::{
    Assignment, Command, DispatchOptions, output::clean, read_markdown, theme::Theme,
    worker::Backend,
};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    prelude::*,
    widgets::{Block, Clear, Paragraph, Wrap},
};
use serde_json::Value;
use std::path::PathBuf;

const TITLE: usize = 0;
const REPO: usize = 1;
const BACKEND: usize = 2;
const MODEL: usize = 3;
const PROJECT: usize = 4;
const WORKER: usize = 5;
const SPEC: usize = 6;
const LABELS: [&str; 7] = [
    "Title",
    "Repository",
    "Backend",
    "Model",
    "Project",
    "Worker",
    "Spec file",
];

pub(super) enum Outcome {
    Editing,
    Cancelled,
    Queued(i64, Option<crate::Scope>),
}

struct Review {
    options: DispatchOptions,
    assignment: Option<Assignment>,
    scroll: u16,
    max_scroll: u16,
}

#[derive(Default)]
pub(super) struct Launcher {
    // Existing assignments keep their ID even if a refresh changes the board order.
    task: Option<i64>,
    values: [String; LABELS.len()],
    backend: Backend,
    focus: usize,
    cursor: usize,
    review: Option<Review>,
    models: Option<super::models::Models>,
    error: String,
}

fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::home_dir()
    {
        return home.join(rest);
    }
    path.into()
}

impl Launcher {
    pub fn scoped(scope: &crate::Scope) -> Self {
        let mut form = Self::default();
        form.values[PROJECT] = scope.project.clone().unwrap_or_default();
        form.values[WORKER] = scope.worker.clone().unwrap_or_default();
        form
    }

    pub fn existing(row: &Value, actor: &str) -> Result<Self> {
        ensure!(
            row["state"] == "assigned" && row["waiting_on"].is_null(),
            "Select an assigned task to dispatch"
        );
        ensure!(row["lead"] == actor, "Only the task lead can dispatch it");
        let mut form = Self {
            task: Some(row["task_id"].as_i64().context("Missing task ID")?),
            focus: REPO,
            ..Self::default()
        };
        for (index, key) in [(TITLE, "title"), (PROJECT, "project"), (WORKER, "worker")] {
            form.values[index] = crate::output::field(row, key);
        }
        Ok(form)
    }

    fn editable(&self, index: usize) -> bool {
        self.task.is_none() || (REPO..=MODEL).contains(&index)
    }

    fn worker(&self) -> String {
        let name = self.values[WORKER].trim();
        if name.is_empty() {
            format!("{}-worker", self.backend.name())
        } else {
            name.to_owned()
        }
    }

    async fn prepare(&self, actor: &str) -> Result<Review> {
        let title = self.values[TITLE].trim();
        ensure!(!title.is_empty(), "Enter a task title");
        let path = self.values[REPO].trim();
        let model = self.values[MODEL].trim();
        let mut options = DispatchOptions {
            repo: if path.is_empty() {
                ".".into()
            } else {
                expand(path)
            },
            backend: self.backend,
            model: (!model.is_empty()).then(|| model.to_string()),
            base: String::new(),
        };
        options.validate_model()?;
        options.resolve().await?;
        let assignment = if self.task.is_none() {
            let project = self.values[PROJECT].trim();
            let project = if project.is_empty() {
                options
                    .repo
                    .file_name()
                    .and_then(|s| s.to_str())
                    .context("Enter a project name")?
            } else {
                project
            };
            let worker = self.worker();
            ensure!(worker != actor, "Choose a worker different from the lead");
            let path = self.values[SPEC].trim();
            let spec = if path.is_empty() {
                None
            } else {
                let path = expand(path);
                ensure!(path.is_file(), "Spec file not found or not a regular file");
                let mut text = path.to_string_lossy().into_owned();
                read_markdown("Spec", &mut text)?;
                Some(text)
            };
            Some(Assignment {
                project: project.into(),
                worker,
                title: title.into(),
                spec,
            })
        } else {
            None
        };
        Ok(Review {
            options,
            assignment,
            scroll: 0,
            max_scroll: 0,
        })
    }

    async fn dispatch(&mut self, client: &Client<'_>) -> Result<Outcome> {
        let Review {
            mut options,
            assignment,
            ..
        } = self.review.take().context("Review the task first")?;
        let repo = options.repo.clone();
        let base = options.base.clone();
        options.resolve().await?;
        ensure!(
            options.repo == repo && options.base == base,
            "HEAD changed. Review again."
        );
        let scope = assignment.as_ref().map(|a| crate::Scope {
            project: Some(a.project.clone()),
            worker: Some(a.worker.clone()),
        });
        let command = if let Some(assignment) = assignment {
            Command::Launch {
                assignment,
                options,
            }
        } else {
            Command::Dispatch {
                profile: None,
                pick: false,
                task: self.task.context("Missing task ID")?,
                options,
            }
        };
        let reply = client.call(command).await?;
        Ok(Outcome::Queued(
            reply["task_id"]
                .as_i64()
                .context("Check Board before retrying")?,
            scope,
        ))
    }

    pub fn repository(&mut self, repo: &std::path::Path) -> Result<()> {
        self.values[REPO] = repo.to_str().context("invalid repo path")?.to_owned();
        self.cursor = self.values[REPO].len();
        Ok(())
    }

    pub async fn models(&mut self, client: &Client<'_>, cancel_form: bool) -> Result<()> {
        self.models = Some(super::models::Models::new(
            &client.call(Command::Catalog).await?,
            cancel_form,
        )?);
        Ok(())
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(picker) = &mut self.models {
            picker.paste(text);
            return;
        }
        if self.review.is_some() || self.focus == BACKEND {
            return;
        }
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        self.insert(&text);
    }

    fn insert(&mut self, text: &str) {
        let value = &mut self.values[self.focus];
        if value.len() + text.len() > 4096 {
            self.error = "Field too long".into();
            return;
        }
        value.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    pub async fn input(&mut self, client: &Client<'_>, key: KeyEvent) -> Outcome {
        match self.handle(client, key).await {
            Ok(action) => action,
            Err(e) => {
                self.error = clean(
                    e.to_string()
                        .lines()
                        .next()
                        .unwrap_or("Could not launch task"),
                );
                Outcome::Editing
            }
        }
    }

    async fn handle(&mut self, client: &Client<'_>, key: KeyEvent) -> Result<Outcome> {
        use KeyCode::*;
        self.error.clear();
        if let Some(models) = &mut self.models {
            use super::models::Action;
            match models.input(key.code) {
                Action::Select(backend, model) => {
                    self.backend = backend;
                    self.values[MODEL] = model;
                    self.focus = MODEL;
                    self.cursor = self.values[MODEL].len();
                    self.models = None;
                }
                Action::Cancel(true) => return Ok(Outcome::Cancelled),
                Action::Cancel(false) => self.models = None,
                Action::Stay => (),
            }
            return Ok(Outcome::Editing);
        }
        if let Some(review) = &mut self.review {
            match key.code {
                Esc => self.review = None,
                Up | Char('k') => review.scroll = review.scroll.saturating_sub(1),
                Down | Char('j') => review.scroll = (review.scroll + 1).min(review.max_scroll),
                Char('y') => return self.dispatch(client).await,
                _ => {}
            }
            return Ok(Outcome::Editing);
        }
        match key.code {
            Esc => return Ok(Outcome::Cancelled),
            Char('p')
                if key
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                self.models(client, false).await?
            }
            Enter => self.review = Some(self.prepare(&client.actor).await?),
            Tab | BackTab | Up | Down => {
                let step = if matches!(key.code, BackTab | Up) {
                    LABELS.len() - 1
                } else {
                    1
                };
                loop {
                    self.focus = (self.focus + step) % LABELS.len();
                    if self.editable(self.focus) {
                        break;
                    }
                }
                self.cursor = self.values[self.focus].len();
            }
            Left | Right | Char('h' | 'l') if self.focus == BACKEND => {
                let backends = Backend::value_variants();
                let i = backends
                    .iter()
                    .position(|b| *b == self.backend)
                    .unwrap_or(0);
                let step = if matches!(key.code, Left | Char('h')) {
                    backends.len() - 1
                } else {
                    1
                };
                self.backend = backends[(i + step) % backends.len()];
            }
            _ if self.focus == BACKEND => {}
            _ => super::edit(&mut self.values[self.focus], &mut self.cursor, key, 4096)?,
        }
        Ok(Outcome::Editing)
    }
}

impl Launcher {
    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }

    pub fn draw(&mut self, f: &mut Frame, theme: Theme) {
        if let Some(models) = &self.models {
            models.draw(f, theme);
            return;
        }
        let bounds = f.area();
        let width = 76.min(bounds.width);
        let height = 19.min(bounds.height);
        let area = Rect::new(
            bounds.x + (bounds.width - width) / 2,
            bounds.y + (bounds.height - height) / 2,
            width,
            height,
        );
        let title = match (self.review.is_some(), self.task) {
            (true, Some(id)) => format!("Review launch · #{id}"),
            (true, None) => "Review launch".into(),
            (_, Some(id)) => format!("Dispatch task #{id}"),
            _ => "New worktree task".into(),
        };
        let block = super::panel(title, theme)
            .style(Style::new().fg(theme.fg).bg(theme.bg))
            .border_style(Style::new().fg(theme.accent));
        let inner = block.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        let [body, status, keys] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let worker = self.worker();
        let (hint, help) = if let Some(review) = &mut self.review {
            let options = &review.options;
            let project = review
                .assignment
                .as_ref()
                .map_or(self.values[PROJECT].as_str(), |a| a.project.as_str());
            let mut lines = vec![
                Line::from(self.values[TITLE].as_str()).bold(),
                Line::default(),
            ];
            let repo = clean(&options.repo.to_string_lossy());
            for (label, value) in [
                ("Repository", repo.as_str()),
                ("Base", &options.base[..12]),
                ("Project", project),
                ("Worker", worker.as_str()),
                ("Backend", options.backend.name()),
                ("Model", options.model.as_deref().unwrap_or("CLI default")),
                ("Spec file", self.values[SPEC].as_str()),
            ] {
                if !value.is_empty() {
                    lines.push(Line::from(vec![
                        format!("{label:<12}").fg(theme.muted),
                        value.fg(theme.fg),
                    ]));
                }
            }
            let review_text = Paragraph::new(lines).wrap(Wrap { trim: false });
            review.max_scroll = review_text
                .line_count(body.width)
                .saturating_sub(body.height as usize) as u16;
            review.scroll = review.scroll.min(review.max_scroll);
            f.render_widget(review_text.scroll((review.scroll, 0)), body);
            (
                "New worktree · May use model credits".fg(theme.warning),
                "y launch   ↑↓ scroll   Esc edit",
            )
        } else {
            self.draw_fields(f, body, theme);
            let hint = if !self.error.is_empty() {
                self.error.as_str().fg(theme.error)
            } else {
                match self.focus {
                    BACKEND => "← → choose worker CLI",
                    REPO => "Path to a Git checkout · ~ supported",
                    MODEL if self.backend == Backend::Amp => "Optional Amp agent mode",
                    MODEL if self.backend == Backend::Opencode => "Optional provider/model",
                    MODEL if self.backend == Backend::Copilot => "Optional Copilot model or auto",
                    WORKER => "Inbox label for this worker",
                    SPEC => "Optional path to a Markdown file",
                    _ => "Only committed files enter the tree",
                }
                .fg(theme.muted)
            };
            (hint, "Tab field  ^P models  Enter review  Esc cancel")
        };
        f.render_widget(Line::from(hint), status);
        f.render_widget(Line::from(help).fg(theme.accent).bold(), keys);
    }

    fn draw_fields(&self, f: &mut Frame, area: Rect, theme: Theme) {
        let worker = self.worker();
        let defaults = [
            "What should the worker do?",
            ".  (current directory)",
            "",
            "CLI default",
            "Repository name",
            &worker,
            "Optional · path to Markdown",
        ];
        let stride = if area.height >= 15 { 2 } else { 1 };
        let top = area.y + (area.height - (6 * stride + 1)) / 2;
        for (i, label) in LABELS.iter().enumerate() {
            if i == SPEC && self.task.is_some() {
                continue;
            }
            let row = Rect::new(area.x, top + i as u16 * stride, area.width, 1);
            let [caption, input] =
                Layout::horizontal([Constraint::Length(14), Constraint::Fill(1)]).areas(row);
            let active = self.focus == i;
            let color = if active { theme.accent } else { theme.muted };
            if active {
                f.render_widget(Block::default().bg(theme.selection), row);
            }
            let marker = if active { "› " } else { "  " };
            f.render_widget(
                Line::from(format!("{marker}{label}")).fg(color).bold(),
                caption,
            );
            if i == BACKEND {
                f.render_widget(
                    Line::from(format!("‹ {} ›", self.backend.name()))
                        .fg(theme.accent)
                        .bold(),
                    input,
                );
                continue;
            }
            let value = &self.values[i];
            let line = if value.is_empty() {
                Line::from(defaults[i]).fg(theme.muted).italic()
            } else {
                Line::from(value.as_str()).fg(if self.editable(i) {
                    theme.fg
                } else {
                    theme.muted
                })
            };
            let mut offset = 0;
            if active {
                let cursor = Line::from(&value[..self.cursor]).width() as u16;
                offset = cursor.saturating_sub(input.width - 1);
                f.set_cursor_position((input.x + cursor - offset, input.y));
            }
            f.render_widget(Paragraph::new(line).scroll((0, offset)), input);
        }
    }
}
