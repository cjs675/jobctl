//! Pin a lead's draft to the event they opened, even as the dashboard refreshes.
use super::Client;
use crate::{
    Command, Decision, MAX_BODY,
    output::{clean, field},
    theme::Theme,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Clear, Paragraph, Wrap},
};
use serde_json::Value;

pub(super) enum Outcome {
    Editing,
    Cancelled,
    Sent(String),
}

pub(super) struct Response {
    task: i64,
    event: i64,
    sender: String,
    excerpt: String,
    failed: bool,
    action: Decision,
    message: String,
    alternate: String,
    cursor: usize,
    error: String,
    confirming: bool,
    scroll: u16,
    max_scroll: u16,
}

impl Response {
    pub fn new(event: &Value) -> Option<Self> {
        let action = match event["kind"].as_str()? {
            "submitted" => Decision::Revise,
            "question" | "failed" | "cancelled" => Decision::Answer,
            _ => return None,
        };
        Some(Self {
            task: event["task_id"].as_i64()?,
            event: event["event_id"].as_i64()?,
            sender: field(event, "sender"),
            excerpt: field(event, "body").chars().take(200).collect(),
            failed: event["kind"] == "failed" || event["kind"] == "cancelled",
            action,
            message: String::new(),
            alternate: String::new(),
            cursor: 0,
            error: String::new(),
            confirming: false,
            scroll: 0,
            max_scroll: 0,
        })
    }

    pub fn paste(&mut self, text: &str) {
        if self.confirming {
            return;
        }
        let text =
            clean(text.replace("\r\n", "\n").replace('\r', "\n").as_str()).replace('\t', "    ");
        if self.message.len() + text.len() > MAX_BODY {
            self.error = "Message exceeds 256 KiB".into();
            return;
        }
        self.message.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    async fn send(&mut self, client: &Client<'_>) -> Outcome {
        let command = Command::Respond {
            event: self.event,
            action: self.action,
            message: self.message.clone(),
        };
        match client.call(command).await {
            Ok(_) => {
                let verb = match self.action {
                    Decision::Answer => "Answered",
                    Decision::Revise => "Requested changes on",
                    Decision::Approve => "Approved",
                };
                Outcome::Sent(format!("{verb} #{}", self.task))
            }
            Err(e) => {
                self.confirming = false;
                self.error = clean(&e.to_string());
                Outcome::Editing
            }
        }
    }

    pub async fn input(&mut self, client: &Client<'_>, key: KeyEvent) -> Outcome {
        use KeyCode::*;
        self.error.clear();
        if self.confirming {
            match key.code {
                Esc => self.confirming = false,
                Up | Char('k') => self.scroll = self.scroll.saturating_sub(1),
                Down | Char('j') => {
                    self.scroll = self.scroll.saturating_add(1).min(self.max_scroll)
                }
                Char('y') => return self.send(client).await,
                _ => (),
            }
        } else {
            match key.code {
                Esc => return Outcome::Cancelled,
                Tab | BackTab if self.action != Decision::Answer => {
                    self.action = if self.action == Decision::Approve {
                        Decision::Revise
                    } else {
                        Decision::Approve
                    };
                    std::mem::swap(&mut self.message, &mut self.alternate);
                    self.cursor = self.message.len();
                }
                Enter if self.message.trim().is_empty() => {
                    self.error = "Enter a message first".into()
                }
                Enter => {
                    self.confirming = true;
                    self.scroll = 0;
                }
                Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => self.paste("\n"),
                _ => {
                    if let Err(e) = super::edit(&mut self.message, &mut self.cursor, key, MAX_BODY)
                    {
                        self.error = e.to_string();
                    }
                }
            }
        }
        Outcome::Editing
    }

    pub fn help(&self) -> &'static str {
        if self.confirming {
            "Sending marks this event read"
        } else {
            "Ctrl+N newline   Ctrl+U clear"
        }
    }

    pub fn draw(&mut self, f: &mut Frame, theme: Theme) {
        let area = f
            .area()
            .centered(Constraint::Length(74), Constraint::Length(17));
        let title = format!("Task #{}   E{}   → {}", self.task, self.event, self.sender);
        let panel = super::panel(title, theme)
            .style(Style::new().fg(theme.fg).bg(theme.bg))
            .border_style(Style::new().fg(theme.accent));
        let inner = panel.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(panel, area);
        let [tabs, preview, body, status, help] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let tab = |action, label: &'static str| {
            if action == self.action {
                Span::styled(label, theme.active_tab())
            } else {
                label.fg(theme.muted)
            }
        };
        let actions = if self.action == Decision::Answer {
            Line::from(tab(Decision::Answer, " Answer "))
        } else {
            Line::from(vec![
                tab(Decision::Revise, " Request changes "),
                tab(Decision::Approve, " Approve "),
            ])
        };
        f.render_widget(actions, tabs);
        f.render_widget(
            Paragraph::new(self.excerpt.as_str())
                .fg(theme.muted)
                .wrap(Wrap { trim: true }),
            Rect {
                height: 2,
                ..preview
            },
        );
        let mut text = self.message.clone();
        if !self.confirming {
            text.insert(self.cursor, '▏');
        }
        let input = super::panel(
            if self.confirming {
                "Confirm message"
            } else {
                "Message"
            }
            .into(),
            theme,
        );
        let inside = input.inner(body);
        f.render_widget(input, body);
        let wrap = Wrap { trim: false };
        let draft = Paragraph::new(text.as_str()).wrap(wrap);
        self.max_scroll = draft
            .line_count(inside.width)
            .saturating_sub(inside.height as usize)
            .min(u16::MAX as usize) as u16;
        if !self.confirming {
            let before = Paragraph::new(&text[..self.cursor + '▏'.len_utf8()]).wrap(wrap);
            self.scroll = before
                .line_count(inside.width)
                .saturating_sub(inside.height as usize)
                .min(self.max_scroll as usize) as u16;
        }
        self.scroll = self.scroll.min(self.max_scroll);
        f.render_widget(draft.scroll((self.scroll, 0)), inside);
        let hint = if !self.error.is_empty() {
            self.error.as_str().fg(theme.error)
        } else if self.action == Decision::Approve {
            "Records approval · Git unchanged".fg(theme.ok)
        } else if self.failed {
            "Manual handoff · No worker restart".fg(theme.warning)
        } else {
            "Resuming a worker may use credits".fg(theme.warning)
        };
        f.render_widget(Line::from(hint), status);
        let keys = if self.confirming {
            match self.action {
                Decision::Answer => "y answer   ↑↓ scroll   Esc edit",
                Decision::Revise => "y request changes  ↑↓ scroll  Esc edit",
                Decision::Approve => "y approve   ↑↓ scroll   Esc edit",
            }
        } else if self.action == Decision::Answer {
            "Enter review   Esc cancel"
        } else {
            "Tab action   Enter review   Esc cancel"
        };
        f.render_widget(Line::from(keys).bold().fg(theme.accent), help);
    }
}
