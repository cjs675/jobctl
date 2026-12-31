//! Keyboard actions share the same handlers as their dashboard shortcuts.
use super::{App, Theme, panel};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Clear, List, ListState},
};

#[derive(Default)]
pub(super) struct Palette {
    query: String,
    index: usize,
    help: bool,
}

type Action = (&'static str, &'static str, &'static str, KeyCode);

impl Palette {
    pub fn help() -> Self {
        Self {
            help: true,
            ..Self::default()
        }
    }

    fn actions(&self, app: &App, actor: &str) -> Vec<Action> {
        use KeyCode::*;
        let mut items: Vec<Action> = vec![];
        if app.live.is_none() {
            items.push(("new", "New worktree task", "n", Char('n')));
            if app.tab == 0
                && app.current().is_some_and(|r| {
                    r["state"] == "assigned" && r["waiting_on"].is_null() && r["lead"] == actor
                })
            {
                items.push(("dispatch", "Dispatch assignment", "d", Char('d')));
                items.push(("model", "Choose worker model", "m", Char('m')));
            }
            if app.current().is_some_and(|row| row["waiting_on"].is_null()) {
                if app.tab == 2 {
                    items.push(("inspect", "Inspect and manage worker", "Enter", Enter));
                }
                items.push(("diff", "Review worktree changes", "D", Char('D')));
            }
            if let Some(action) = app.response_hint(actor) {
                items.push((action, "Respond to event", "Enter", Enter));
            }
            items.extend([
                ("project", "Choose project or worker", "p", Char('p')),
                (
                    "sidebar",
                    if app.workspace.prefs.collapsed {
                        "Show sidebar"
                    } else {
                        "Hide sidebar"
                    },
                    "^S",
                    Char('s'),
                ),
                (
                    "focus",
                    if app.workspace.prefs.focus {
                        "Leave focus mode"
                    } else {
                        "Focus on selection"
                    },
                    "z",
                    Char('z'),
                ),
                ("live", "Live activity", "f", Char('f')),
                ("filter", "Find in this tab", "/", Char('/')),
                ("theme", "Change theme", "t", Char('t')),
            ]);
        } else {
            items.push(("back", "Return to dashboard", "Esc", Char('f')));
        }
        items.extend([
            ("board", "Task board", "1", Char('1')),
            ("inbox", "Unread messages", "2", Char('2')),
            ("runs", "Worker sessions", "3", Char('3')),
            (
                "motion",
                if app.paused {
                    "Resume motion"
                } else {
                    "Pause motion"
                },
                "v",
                Char('v'),
            ),
            ("refresh", "Refresh now", "r", Char('r')),
            ("update", "Check for jobctl updates", "U", Char('U')),
            ("help", "Keyboard shortcuts", "?", Char('?')),
            ("quit", "Close dashboard", "q", Char('q')),
        ]);
        let query = self.query.trim().trim_start_matches('/').to_lowercase();
        items.retain(|(name, desc, _, _)| {
            name.contains(&query) || desc.to_lowercase().contains(&query)
        });
        items.sort_by_key(|(name, _, _, _)| (!name.starts_with(&query), name.len() != query.len()));
        items
    }

    pub fn paste(&mut self, text: &str) {
        if !self.help {
            self.query.extend(
                text.chars()
                    .filter(|c| !c.is_control())
                    .take(64usize.saturating_sub(self.query.chars().count())),
            );
            self.index = 0;
        }
    }

    pub fn input(&mut self, app: &App, actor: &str, key: KeyEvent) -> Option<KeyCode> {
        use KeyCode::*;
        if key.code == Esc || key == KeyEvent::new(Char('p'), KeyModifiers::CONTROL) {
            return Some(Esc);
        }
        if self.help {
            if matches!(key.code, Char('?' | 'q') | Enter) {
                return Some(Esc);
            }
            return None;
        }
        let items = self.actions(app, actor);
        let n = items.len().max(1);
        match key.code {
            Enter => return items.get(self.index.min(n - 1)).map(|i| i.3),
            Up | BackTab => self.index = (self.index + n - 1) % n,
            Down | Tab => self.index = (self.index + 1) % n,
            Backspace => {
                self.query.pop();
                self.index = 0;
            }
            Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.query.clear();
                self.index = 0;
            }
            Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.paste(&c.to_string())
            }
            _ => (),
        }
        None
    }

    pub fn draw(&self, app: &App, f: &mut Frame, actor: &str, theme: Theme) {
        let area = f.area().centered(
            Constraint::Length(64),
            Constraint::Length(if self.help { 13 } else { 17 }),
        );
        let title = if self.help {
            "Keyboard shortcuts"
        } else {
            "Command palette"
        };
        let items = self.actions(app, actor);
        let heading = if self.help || items.is_empty() {
            title.to_owned()
        } else {
            format!(
                "{title}   {} / {}",
                (self.index + 1).min(items.len()),
                items.len()
            )
        };
        let block = panel(heading, theme)
            .border_style(Style::new().fg(theme.accent))
            .style(Style::new().fg(theme.fg).bg(theme.bg));
        let inner = block.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        if self.help {
            let shortcuts = [
                ("Ctrl+P / :", "Command palette"),
                ("p / Ctrl+S", "Projects / sidebar"),
                ("z / f", "Focus / live monitor"),
                ("j k / h l", "Move / history or feed"),
                ("gg / G", "First / last"),
                ("gt / gT", "Next / previous tab"),
                ("Ctrl+U / D", "Scroll half a page"),
                ("n / d / D", "New / dispatch / diff"),
                ("Enter / a", "Respond / acknowledge"),
                ("/  t  U", "Filter / themes / updates"),
                ("q / ^C ^C", "Quit / stop idle daemon"),
            ];
            let lines = shortcuts.map(|(key, label)| {
                Line::from(vec![format!("{key:<13}").fg(theme.accent), label.into()])
            });
            f.render_widget(List::new(lines), inner);
            return;
        }
        let [search, _, rows, _, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let line = Line::from(vec![
            "› ".fg(theme.accent),
            self.query.as_str().into(),
            "▏".fg(theme.accent),
        ]);
        let scroll = line.width().saturating_sub(search.width as usize) as u16;
        f.render_widget(
            ratatui::widgets::Paragraph::new(line).scroll((0, scroll)),
            search,
        );
        if items.is_empty() {
            f.render_widget(Line::from(" No matching commands").fg(theme.muted), rows);
        } else {
            let lines = items.iter().map(|(name, desc, key, _)| {
                let label = format!("/{name}");
                let width = rows.width.saturating_sub(19) as usize;
                Line::from(vec![
                    format!("{label:<11}").fg(theme.accent),
                    format!("{desc:<width$.width$}").into(),
                    format!("{key:>5}").fg(theme.muted),
                ])
            });
            let list = List::new(lines)
                .highlight_symbol("› ")
                .highlight_style(Style::new().bg(theme.selection).bold().underlined());
            f.render_stateful_widget(
                list,
                rows,
                &mut ListState::default().with_selected(Some(self.index.min(items.len() - 1))),
            );
        }
        f.render_widget(
            Line::from("↑↓ move   Enter select   Esc cancel")
                .centered()
                .fg(theme.muted),
            foot,
        );
    }
}
