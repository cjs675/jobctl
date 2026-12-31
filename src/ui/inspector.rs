use super::{Client, Command, Theme, Value, field, panel};
use anyhow::{Context, Result};
use crossterm::event::KeyCode;
use ratatui::{prelude::*, widgets::Paragraph};

pub(super) struct Inspector {
    task: i64,
    row: Value,
    confirm: bool,
}

impl Inspector {
    pub async fn open(client: &Client<'_>, task: i64) -> Result<Self> {
        let row = client.call(Command::Inspect { task }).await?;
        Ok(Self {
            task,
            row,
            confirm: false,
        })
    }

    fn action(&self, actor: &str) -> Option<&'static str> {
        if self.row["lead"] != actor {
            return None;
        }
        match (self.row["state"].as_str()?, self.row["phase"].as_str()?) {
            ("running", "queued" | "preparing" | "watching")
                if self.row["cancel_requested"] != 1 =>
            {
                Some("cancel")
            }
            ("blocked", "failed" | "cancelled") => Some("retry"),
            _ => None,
        }
    }

    pub async fn input(&mut self, client: &Client<'_>, code: KeyCode) -> Result<Option<String>> {
        use KeyCode::*;
        let action = self.action(&client.actor);
        if std::mem::take(&mut self.confirm) {
            if code == Char('y')
                && let Some(action) = action
            {
                let prompt = self.row["prompt_id"]
                    .as_str()
                    .context("missing attempt")?
                    .to_owned();
                let result = client
                    .call(Command::Control {
                        task: self.task,
                        prompt,
                        retry: action == "retry",
                    })
                    .await?;
                return Ok(Some(format!("#{}  {}", self.task, field(&result, "phase"))));
            }
        } else {
            match code {
                Esc | Char('q') => return Ok(Some(String::new())),
                Char('r') => *self = Self::open(client, self.task).await?,
                Char('x') if action == Some("cancel") => self.confirm = true,
                Char('R') if action == Some("retry") => self.confirm = true,
                _ => (),
            }
        }
        Ok(None)
    }

    pub fn draw(&self, f: &mut Frame, theme: Theme, actor: &str) {
        let [area, foot] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(f.area());
        let get = |key: &str| field(&self.row, key);
        let state = if self.row["cancel_requested"] == 1 && self.row["state"] == "running" {
            "cancelling".into()
        } else if self.row["stalled"] == true {
            format!("{} · quiet", get("phase"))
        } else {
            get("phase")
        };
        let mut lines = vec![
            Line::from(format!(
                " {}  {}  ·  {}",
                get("backend"),
                get("model"),
                state
            ))
            .fg(theme.accent),
            Line::from(format!(" {}", get("title"))),
            Line::from(format!(" {}", get("worktree"))).fg(theme.muted),
            Line::default(),
            Line::from(" Turn    Outcome      Queue ms    Run ms    Input    Output   USD")
                .fg(theme.muted),
        ];
        if let Some(rows) = self.row["attempts"].as_array() {
            for row in rows
                .iter()
                .rev()
                .take(area.height.saturating_sub(7) as usize)
            {
                let val = |key: &str| {
                    if row[key].is_null() {
                        "–".into()
                    } else {
                        field(row, key)
                    }
                };
                lines.push(Line::from(format!(
                    " {:<7} {:<12} {:>8} {:>9} {:>8} {:>8}   {}",
                    val("id"),
                    val("outcome"),
                    val("queue_ms"),
                    val("duration_ms"),
                    val("input_tokens"),
                    val("output_tokens"),
                    val("cost_usd")
                )));
            }
        }
        f.render_widget(
            Paragraph::new(lines).block(panel(format!("Run #{} · snapshot", self.task), theme)),
            area,
        );
        let hint = match (self.action(actor), self.confirm) {
            (Some("retry"), true) => "y retry · may bill twice   Esc back",
            (Some(_), true) => "y cancel turn, keep files   Esc back",
            (Some("retry"), _) => "R retry   r refresh   Esc close",
            (Some(_), _) => "x cancel   r refresh   Esc close",
            _ => "r refresh   Esc close",
        };
        f.render_widget(Paragraph::new(hint).fg(theme.accent), foot);
    }
}
