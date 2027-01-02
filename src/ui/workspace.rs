//! The dashboard's project tree and per-home display preferences.
use super::{Scope, Theme, panel};
use anyhow::Result;
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Clear, List, ListState},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, path::Path};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub collapsed: bool,
    pub focus: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            collapsed: true,
            focus: false,
        }
    }
}

impl Preferences {
    pub fn load(home: &Path) -> Self {
        fs::read(home.join("layout.json"))
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(self, home: &Path) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(home)?;
        serde_json::to_writer(&mut temp, &self)?;
        temp.persist(home.join("layout.json"))?;
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct Snapshot {
    pub rows: Option<Vec<Value>>,
    pub cursor: Option<i64>,
    pub unread: usize,
    pub groups: Vec<Group>,
    pub capacity: crate::store::Capacity,
}

#[derive(Deserialize)]
pub(super) struct Group {
    project: String,
    worker: String,
    open: usize,
    running: usize,
    blocked: usize,
    submitted: usize,
}

#[derive(Default)]
struct Entry {
    scope: Scope,
    open: usize,
    running: usize,
    blocked: usize,
    submitted: usize,
}

impl Entry {
    fn add(&mut self, group: &Group) {
        self.open += group.open;
        self.running += group.running;
        self.blocked += group.blocked;
        self.submitted += group.submitted;
    }

    fn line(&self, theme: Theme, selected: bool) -> Line<'_> {
        let mut spans = vec![if selected {
            "▌".fg(theme.accent)
        } else {
            " ".into()
        }];
        if let Some(worker) = &self.scope.worker {
            spans.push("  ".into());
            spans.push(if self.blocked > 0 {
                "? ".fg(theme.warning)
            } else if self.submitted > 0 {
                "◆ ".fg(theme.ok)
            } else if self.running > 0 {
                "● ".fg(theme.info)
            } else if self.open > 0 {
                "○ ".fg(theme.accent)
            } else {
                "✓ ".fg(theme.muted)
            });
            spans.push(worker.as_str().into());
        } else {
            let name = self.scope.project.as_deref().unwrap_or("All projects");
            spans.push(
                if self.scope.project.is_some() {
                    "▾ "
                } else {
                    "  "
                }
                .fg(theme.muted),
            );
            spans.push(name.bold());
        }
        if self.scope.worker.is_none() || self.open > 1 {
            spans.push(format!("  {}", self.open).fg(theme.muted));
        }
        Line::from(spans)
    }
}

#[derive(Default)]
pub(super) struct Workspace {
    pub prefs: Preferences,
    pub scope: Scope,
    entries: Vec<Entry>,
    cursor: Option<usize>,
}

impl Workspace {
    pub fn load(home: &Path) -> Self {
        Self {
            prefs: Preferences::load(home),
            ..Self::default()
        }
    }

    pub fn update(&mut self, groups: Vec<Group>) {
        // Refresh can insert a project above the cursor. Keep the highlighted identity.
        let highlight = self
            .cursor
            .and_then(|i| self.entries.get(i))
            .map(|e| e.scope.clone());
        let mut entries = vec![Entry::default()];
        let mut project = 0;
        for group in groups {
            if entries[project].scope.project.as_ref() != Some(&group.project) {
                project = entries.len();
                entries.push(Entry {
                    scope: Scope {
                        project: Some(group.project.clone()),
                        worker: None,
                    },
                    ..Entry::default()
                });
            }
            entries[0].add(&group);
            entries[project].add(&group);
            let mut worker = Entry::default();
            worker.add(&group);
            worker.scope = Scope {
                project: Some(group.project),
                worker: Some(group.worker),
            };
            entries.push(worker);
        }
        self.entries = entries;
        if let Some(scope) = highlight {
            self.cursor = Some(self.position(&scope));
        }
    }

    fn position(&self, scope: &Scope) -> usize {
        self.entries
            .iter()
            .position(|e| &e.scope == scope)
            .unwrap_or(0)
    }

    pub fn choosing(&self) -> bool {
        self.cursor.is_some()
    }

    pub fn open(&mut self) {
        self.cursor = Some(self.position(&self.scope));
    }

    pub fn input(&mut self, key: KeyCode) -> bool {
        use KeyCode::*;
        let Some(i) = self.cursor else { return false };
        let last = self.entries.len().saturating_sub(1);
        self.cursor = match key {
            Esc | Char('p' | 'q') => None,
            Up | Char('k') => Some(i.saturating_sub(1)),
            Down | Char('j') => Some((i + 1).min(last)),
            Home | Char('g') => Some(0),
            End | Char('G') => Some(last),
            Enter => {
                self.cursor = None;
                if let Some(entry) = self.entries.get(i) {
                    self.scope = entry.scope.clone();
                    return true;
                }
                return false;
            }
            _ => Some(i),
        };
        false
    }

    pub fn label(&self) -> String {
        match (&self.scope.project, &self.scope.worker) {
            (Some(p), Some(w)) => format!("  ·  {p} / {w}"),
            (Some(p), None) => format!("  ·  {p}"),
            _ => String::new(),
        }
    }

    pub fn pinned(&self, area: Rect) -> bool {
        !self.prefs.collapsed && area.width >= 122 && area.height >= 18 && self.entries.len() > 1
    }

    pub fn draw(&self, f: &mut Frame, area: Rect, theme: Theme) {
        f.render_widget(Clear, area);
        let border = panel("Projects".into(), theme)
            .style(Style::new().fg(theme.fg).bg(theme.bg))
            .border_style(Style::new().fg(if self.choosing() {
                theme.accent
            } else {
                theme.border
            }));
        let inner = border.inner(area);
        f.render_widget(border, area);
        let [rows, _, totals, help] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let active = self.position(&self.scope);
        let items = self.entries.iter().enumerate().map(|(i, e)| {
            let line = e.line(theme, i == active);
            if i == active {
                line.fg(theme.accent)
            } else {
                line
            }
        });
        let list = List::new(items).highlight_style(if self.choosing() {
            Style::new()
                .bg(theme.selection)
                .fg(theme.accent)
                .bold()
                .underlined()
        } else {
            Style::default()
        });
        let mut state = ListState::default().with_selected(self.cursor.or(Some(active)));
        f.render_stateful_widget(list, rows, &mut state);
        if let Some(all) = self.entries.first() {
            f.render_widget(
                Line::from(vec![
                    format!("● {}  ", all.running).fg(theme.info),
                    format!("? {}  ", all.blocked).fg(theme.warning),
                    format!("◆ {}", all.submitted).fg(theme.ok),
                ]),
                totals,
            );
        }
        let hint = if self.choosing() {
            "Enter select  Esc back"
        } else {
            "p select  ^S hide"
        };
        f.render_widget(Line::from(hint).fg(theme.muted), help);
    }
}
