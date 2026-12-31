use super::{Theme, Value, clean, panel};
use crate::worker::Backend;
use anyhow::{Context, Result};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Clear, List, ListItem, ListState, Paragraph},
};

struct Choice {
    backend: Backend,
    model: String,
    source: String,
    available: bool,
}
impl Choice {
    fn provider(&self) -> &str {
        if matches!(self.backend, Backend::Opencode | Backend::Pi | Backend::Omp)
            && let Some((provider, _)) = self.model.split_once('/')
        {
            return provider;
        }
        "CLI configured"
    }
    fn label(&self) -> &str {
        if self.model.is_empty() {
            "CLI default"
        } else {
            &self.model
        }
    }
}

#[derive(Default)]
pub(super) struct Models {
    choices: Vec<Choice>,
    query: String,
    provider: bool,
    index: usize,
    cancel_form: bool,
}

pub(super) enum Action {
    Stay,
    Cancel(bool),
    Select(Backend, String),
}

impl Models {
    pub fn new(data: &Value, cancel_form: bool) -> Result<Self> {
        let mut choices = Vec::new();
        let workers = data["workers"].as_object().context("missing worker list")?;
        let add = |choices: &mut Vec<Choice>, backend: Backend, model: String, source: String| {
            choices.push(Choice {
                backend,
                available: data["workers"][backend.name()]["available"] == true,
                model,
                source,
            })
        };
        for key in ["profiles", "recent"] {
            for item in data[key].as_array().context("missing choices")? {
                let backend = serde_json::from_value(item["backend"].clone())?;
                let model = item["model"].as_str().unwrap_or("").to_owned();
                if key == "recent"
                    && choices
                        .iter()
                        .any(|c: &Choice| c.backend == backend && c.model == model)
                {
                    continue;
                }
                add(
                    &mut choices,
                    backend,
                    model,
                    item["name"].as_str().unwrap_or("recent").into(),
                );
            }
        }
        for name in workers.keys() {
            add(
                &mut choices,
                serde_json::from_value(Value::String(name.clone()))?,
                String::new(),
                "default".into(),
            )
        }
        choices.sort_by_key(|c| !c.available);
        Ok(Self {
            choices,
            cancel_form,
            ..Self::default()
        })
    }
    fn rows(&self) -> Vec<&Choice> {
        let query = self.query.to_lowercase();
        let mut rows: Vec<_> = self
            .choices
            .iter()
            .filter(|c| {
                format!(
                    "{} {} {} {}",
                    c.backend.name(),
                    c.label(),
                    c.source,
                    c.provider()
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();
        if self.provider {
            rows.sort_by_key(|c| (!c.available, c.provider(), c.backend.name()))
        }
        rows
    }
    pub fn paste(&mut self, text: &str) {
        self.query.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .take(64usize.saturating_sub(self.query.chars().count())),
        );
        self.index = 0;
    }
    pub fn input(&mut self, code: KeyCode) -> Action {
        use KeyCode::*;
        match code {
            Esc => return Action::Cancel(self.cancel_form),
            Up => self.index = self.index.saturating_sub(1),
            Down => self.index = (self.index + 1).min(self.rows().len().saturating_sub(1)),
            Tab => {
                self.provider = !self.provider;
                self.index = 0;
            }
            Enter => {
                if let Some(c) = self.rows().get(self.index)
                    && c.available
                {
                    return Action::Select(c.backend, c.model.clone());
                }
            }
            Backspace => {
                self.query.pop();
                self.index = 0;
            }
            Char(c) => self.paste(&c.to_string()),
            _ => (),
        }
        Action::Stay
    }
    pub fn draw(&self, f: &mut Frame, theme: Theme) {
        let area = f
            .area()
            .centered(Constraint::Length(84), Constraint::Length(19));
        let block = panel(
            if self.provider {
                "Models by provider"
            } else {
                "Worker models"
            }
            .into(),
            theme,
        )
        .style(Style::new().bg(theme.bg).fg(theme.fg));
        let [search, items, hint, foot] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(block.inner(area));
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(format!(" / {}▏", self.query)).fg(theme.accent),
            search,
        );
        let rows = self.rows();
        let list = rows.iter().map(|c| {
            let source = if !c.available {
                "missing"
            } else if self.provider {
                c.provider()
            } else {
                &c.source
            };
            ListItem::new(Line::from(vec![
                format!(" {:<10}", c.backend.name()).fg(if c.available {
                    theme.accent
                } else {
                    theme.muted
                }),
                format!("{:<17.16}", clean(source)).fg(theme.muted),
                clean(c.label()).into(),
            ]))
        });
        let message = match rows.get(self.index) {
            None => " No matches. Backspace to broaden search",
            Some(c) if !c.available => " Missing on daemon PATH · check jobctl doctor",
            _ => " Edit the model or mode before review",
        };
        f.render_stateful_widget(
            List::new(list)
                .highlight_symbol("▸ ")
                .highlight_style(Style::default().add_modifier(Modifier::REVERSED)),
            items,
            &mut ListState::default().with_selected(Some(self.index)),
        );
        f.render_widget(Paragraph::new(message).fg(theme.muted), hint);
        f.render_widget(
            Paragraph::new(" ↑↓ move  Tab sort  Enter edit  Esc back").fg(theme.accent),
            foot,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_filters_and_rejects_unavailable_workers() {
        let data = serde_json::json!({"workers":{"codex":{"available":true},"amp":{"available":false}},"profiles":[{"backend":"codex","model":"tiny","name":"fast"}],"recent":[{"backend":"codex","model":"tiny"}]});
        let mut m = Models::new(&data, true).unwrap();
        assert_eq!(m.rows().len(), 3);
        m.paste("fast");
        assert!(matches!(m.input(KeyCode::Enter),Action::Select(Backend::Codex,s) if s=="tiny"));
        m.query.clear();
        m.paste("amp");
        assert!(matches!(m.input(KeyCode::Enter), Action::Stay));
        assert!(matches!(m.input(KeyCode::Esc), Action::Cancel(true)));
    }
}
