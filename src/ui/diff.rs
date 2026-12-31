use super::{Client, Command, Theme, Value, clean, panel};
use crate::review::{Tree, preview};
use anyhow::{Result, ensure};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Paragraph, Wrap},
};

pub(super) struct Diff {
    task: i64,
    target: String,
    commit: String,
    head: String,
    lines: Vec<String>,
    scroll: u16,
    maximum: u16,
    allowed: bool,
    confirm: bool,
}
impl Diff {
    pub async fn open(client: &Client<'_>, task: i64) -> Result<Self> {
        let row = client.call(Command::Inspect { task }).await?;
        let tree = Tree::load(&row).await?;
        let data = tree.diff().await?;
        Ok(Self::new(task, &row, &client.actor, &data))
    }

    fn new(task: i64, row: &Value, actor: &str, data: &Value) -> Self {
        let get = |key: &str| data[key].as_str().unwrap_or("").to_owned();
        Self {
            task,
            target: get("target"),
            commit: get("commit"),
            head: get("target_head"),
            allowed: row["state"] == "approved"
                && row["lead"] == actor
                && data["truncated"] == false
                && data["status"] == ""
                && !get("target").is_empty(),
            lines: clean(&preview(data)).lines().map(str::to_owned).collect(),
            scroll: 0,
            maximum: 0,
            confirm: false,
        }
    }

    async fn integrate(&self, client: &Client<'_>) -> Result<()> {
        let row = client.call(Command::Inspect { task: self.task }).await?;
        let tree = Tree::load(&row).await?;
        ensure!(tree.head == self.head, "target changed. Review again");
        tree.integrate(&row, &client.actor, &self.commit, &self.target)
            .await?;
        Ok(())
    }

    pub async fn input(&mut self, client: &Client<'_>, code: KeyCode) -> Result<Option<String>> {
        use KeyCode::*;
        if std::mem::take(&mut self.confirm) {
            if code == Char('y') {
                self.integrate(client).await?;
                return Ok(Some(format!(
                    "Integrated #{} into {}",
                    self.task, self.target
                )));
            }
            return Ok(None);
        }
        match code {
            Esc | Char('q') => return Ok(Some(String::new())),
            Char('i') if self.allowed => self.confirm = true,
            Down | Char('j') => self.scroll = self.scroll.saturating_add(1),
            Up | Char('k') => self.scroll = self.scroll.saturating_sub(1),
            PageDown => self.scroll = self.scroll.saturating_add(10),
            PageUp => self.scroll = self.scroll.saturating_sub(10),
            Home | Char('g') => self.scroll = 0,
            End | Char('G') => self.scroll = self.maximum,
            _ => (),
        }
        self.scroll = self.scroll.min(self.maximum);
        Ok(None)
    }

    pub fn draw(&mut self, f: &mut Frame, theme: Theme) {
        let [area, foot] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(f.area());
        let lines = self
            .lines
            .iter()
            .map(|s| {
                let color = match s.as_bytes().first() {
                    Some(b'+') => theme.ok,
                    Some(b'-') => theme.error,
                    Some(b'@') => theme.accent,
                    _ => theme.fg,
                };
                Line::from(s.as_str().fg(color))
            })
            .collect::<Vec<_>>();
        let block = panel(format!("Diff #{}", self.task), theme);
        let content = Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false });
        self.maximum = content
            .line_count(area.width)
            .saturating_sub(area.height as usize)
            .min(u16::MAX as usize) as u16;
        self.scroll = self.scroll.min(self.maximum);
        f.render_widget(content.scroll((self.scroll, 0)), area);
        let hint = if self.confirm {
            format!(
                "y fast-forward {} to {:.10} · Esc back",
                self.target, self.commit
            )
        } else if self.allowed {
            "j/k scroll   i integrate   Esc close".into()
        } else {
            "j/k scroll   Esc close · review only".into()
        };
        f.render_widget(Paragraph::new(clean(&hint)).fg(theme.accent), foot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn integration_needs_clean_complete_lead_review_and_confirmation() {
        let client = Client {
            home: std::path::Path::new("."),
            actor: "lead".into(),
            auto_start: false,
        };
        let row = json!({"lead":"lead","state":"approved"});
        let mut data = json!({"target":"main","status":"","truncated":false});
        let mut d = Diff::new(1, &row, "lead", &data);
        d.input(&client, KeyCode::Char('i')).await.unwrap();
        assert!(d.confirm);
        d.input(&client, KeyCode::Esc).await.unwrap();
        assert!(!d.confirm);
        assert!(!Diff::new(1, &row, "other", &data).allowed);
        data["truncated"] = json!(true);
        assert!(!Diff::new(1, &row, "lead", &data).allowed);
    }
}
