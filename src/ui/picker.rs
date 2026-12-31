use crate::theme::{THEMES, Theme};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Clear, List, ListState},
};
use std::path::Path;

#[derive(Default)]
pub(super) struct Picker {
    query: String,
    index: usize,
    failed: bool,
}

impl Picker {
    pub fn new(saved: Theme) -> Self {
        Self {
            index: THEMES.iter().position(|&t| t == saved).unwrap_or(0),
            ..Self::default()
        }
    }

    fn matches(&self) -> impl Iterator<Item = Theme> + '_ {
        let query = self.query.to_ascii_lowercase().replace(['-', '_'], " ");
        THEMES
            .iter()
            .copied()
            .filter(move |t| t.name.to_ascii_lowercase().contains(&query))
    }

    pub fn preview(&self) -> Option<Theme> {
        self.matches().nth(self.index)
    }

    // Return true when the picker should close. Only Enter changes the saved preference.
    pub fn input(&mut self, key: KeyCode, home: &Path, saved: &mut Theme) -> bool {
        use KeyCode::*;
        self.failed = false;
        let count = self.matches().count().max(1);
        match key {
            Esc => return true,
            Enter => {
                if let Some(theme) = self.preview() {
                    if theme.save(home).is_err() {
                        self.failed = true;
                    } else {
                        *saved = theme;
                        return true;
                    }
                }
            }
            Up | BackTab => self.index = (self.index + count - 1) % count,
            Down | Tab => self.index = (self.index + 1) % count,
            Char('j' | 'k') if self.query.is_empty() => {
                return self.input(if key == Char('j') { Down } else { Up }, home, saved);
            }
            Backspace => {
                self.query.pop();
                self.index = 0;
            }
            Char(c) if !c.is_control() && self.query.len() < 28 => {
                self.query.push(c);
                self.index = 0;
            }
            _ => {}
        }
        false
    }

    pub fn draw(&self, f: &mut Frame, saved: Theme) {
        let theme = self.preview().unwrap_or(saved);
        let bounds = f.area();
        let width = 44.min(bounds.width);
        let height = (THEMES.len() as u16 + 6).min(bounds.height);
        let area = Rect::new(
            bounds.x + (bounds.width - width) / 2,
            bounds.y + (bounds.height - height) / 2,
            width,
            height,
        );
        let block = super::panel("Change theme".into(), theme)
            .style(Style::new().fg(theme.fg).bg(theme.bg))
            .border_style(Style::new().fg(theme.accent));
        let inner = block.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        let [search, _, rows, _, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let hint = if self.query.is_empty() {
            "Type to filter".to_owned()
        } else {
            format!("{}▏", self.query)
        };
        f.render_widget(
            Line::from(vec![" / ".fg(theme.accent), hint.fg(theme.muted)]),
            search,
        );
        if self.preview().is_none() {
            f.render_widget(Line::from(" No matching themes").fg(theme.muted), rows);
        } else {
            let items = self.matches().map(|t| {
                let mut spans = vec![
                    if saved == t {
                        "✓ ".fg(theme.ok)
                    } else {
                        "  ".into()
                    },
                    format!("{:<20}", t.name).into(),
                ];
                for color in [t.accent, t.info, t.ok, t.warning, t.error] {
                    spans.push("██".fg(color));
                }
                Line::from(spans)
            });
            let list = List::new(items)
                .highlight_symbol("› ".fg(theme.accent))
                .highlight_style(Style::new().bg(theme.selection).bold());
            f.render_stateful_widget(
                list,
                rows,
                &mut ListState::default().with_selected(Some(self.index)),
            );
        }
        let help = if self.failed {
            "Save failed · check JOBCTL_HOME".fg(theme.error)
        } else {
            "↑↓ preview   Enter save   Esc cancel".fg(theme.muted)
        };
        f.render_widget(Line::from(help).centered(), footer);
    }
}
