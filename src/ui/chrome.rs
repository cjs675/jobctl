//! Dashboard navigation, status and empty states.
use super::{
    App, TABS, Theme, clean,
    motion::{Ribbon, logo},
};
use ratatui::prelude::*;

fn navigation(f: &mut Frame, area: Rect, app: &App, theme: Theme, brand: bool) {
    let mut spans = Vec::new();
    if brand {
        spans.push(Span::styled(" jobctl ", theme.badge()));
    }
    for (i, name) in TABS.iter().enumerate() {
        let badge = match (i, app.unread) {
            (1, 50..) => " 50+".to_owned(),
            (1, n) if n > 0 => format!(" {n}"),
            (0 | 2, _) if i == app.tab && !app.rows.is_empty() => format!(" {}", app.rows.len()),
            _ => String::new(),
        };
        let tab = Span::raw(format!(" {} {name}{badge} ", i + 1));
        spans.push(" ".into());
        spans.push(if i == app.tab {
            tab.style(theme.active_tab())
        } else {
            tab.fg(theme.muted)
        });
    }
    f.render_widget(Line::from(spans), area);
}

impl App {
    pub(super) fn is_active(&self, row: &serde_json::Value) -> bool {
        match self.tab {
            0 => row["state"] == "running",
            2 => matches!(
                row["phase"].as_str(),
                Some("watching" | "preparing" | "queued")
            ),
            _ => false,
        }
    }

    pub(super) fn empty(&self) -> bool {
        self.rows.is_empty() && self.filter.is_empty() && !self.editing
    }

    pub(super) fn expanded(&self, area: Rect) -> bool {
        !self.empty() && area.width >= 80 && area.height >= 24
    }

    pub(super) fn header(
        &self,
        f: &mut Frame,
        area: Rect,
        theme: Theme,
        actor: &str,
        body: Rect,
    ) -> Ribbon {
        let active = self.rows.iter().filter(|row| self.is_active(row)).count();
        let motion = if self.paused {
            "v resume motion"
        } else {
            "v pause motion"
        };
        let actor =
            Line::from(vec!["● ".fg(theme.ok), clean(actor).bold(), "  ".into()]).right_aligned();
        let expanded = area.height > 2;
        let [top, nav] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
        let band = if expanded {
            let [mark, band, stats] = Layout::horizontal([
                Constraint::Length(32),
                Constraint::Fill(1),
                Constraint::Length(22),
            ])
            .areas(top);
            logo(f, mark, theme);
            let line = |n| Rect::new(stats.x, stats.y + n, stats.width, 1);
            f.render_widget(actor, line(0));
            let count = match self.tab {
                1 => format!("{} unread", self.rows.len()),
                2 => format!(
                    "{}/{} active",
                    self.capacity.active, self.capacity.max_workers
                ),
                _ => format!("{active} active"),
            };
            f.render_widget(
                Line::from(format!("{count}  "))
                    .fg(theme.accent)
                    .right_aligned(),
                line(1),
            );
            f.render_widget(
                Line::from(format!("{motion}  "))
                    .fg(theme.muted)
                    .right_aligned(),
                line(2),
            );
            if self.tab == 2 {
                let cap = self.capacity;
                let color = if cap.active >= cap.max_workers && cap.queued >= cap.max_queue {
                    theme.warning
                } else {
                    theme.muted
                };
                f.render_widget(
                    Line::from(format!("{}/{} queued  ", cap.queued, cap.max_queue))
                        .fg(color)
                        .right_aligned(),
                    line(3),
                );
            }
            navigation(f, nav, self, theme, false);
            f.render_widget(
                Line::from(format!("theme {}  ", theme.name))
                    .fg(theme.muted)
                    .right_aligned(),
                Rect::new(stats.x, nav.y, stats.width, 1),
            );
            band
        } else {
            navigation(f, top, self, theme, !self.empty());
            if top.width >= 64 {
                let width = (top.width - 44).min(22);
                f.render_widget(actor, Rect::new(top.right() - width, top.y, width, 1));
            }
            if self.empty() {
                self.welcome(f, body, theme)
            } else if area.width < 84 {
                nav
            } else {
                Rect::new(top.x + 44, top.y, top.width - 68, 1)
            }
        };
        let has = |state| {
            self.rows
                .iter()
                .any(|r| r[["state", "kind", "phase"][self.tab]] == state)
        };
        let signal = if has("failed") {
            Some(theme.error)
        } else if has("blocked") || has("question") {
            Some(theme.warning)
        } else if has("submitted") {
            Some(theme.ok)
        } else {
            None
        };
        Ribbon {
            signal,
            area: band,
            theme,
            active: active > 0,
            workers: Vec::new(),
        }
    }

    fn welcome(&self, f: &mut Frame, area: Rect, theme: Theme) -> Rect {
        let height = area.height.saturating_sub(11).clamp(2, 13);
        let gap = u16::from(area.height >= 14);
        let y = area.y + area.height.saturating_sub(height + 7 + gap * 2) / 2;
        logo(f, Rect::new(area.x, y, area.width, 4), theme);
        let band = Rect::new(area.x + 1, y + 4 + gap, area.width - 2, height);
        let (message, key, action) = [
            ("No tasks yet", " n ", "New worktree task"),
            ("Inbox clear", " 1 ", "Return to Board"),
            ("No runs yet", " 1 ", "Dispatch from Board"),
        ][self.tab];
        let row = |offset| Rect::new(area.x, band.bottom() + gap + offset, area.width, 1);
        f.render_widget(Line::from(message).fg(theme.muted).centered(), row(0));
        f.render_widget(
            Line::from(vec![
                Span::styled(key, theme.badge()),
                format!("  {action}").bold(),
            ])
            .centered(),
            row(2),
        );
        band
    }

    pub(super) fn shortcuts(&self, f: &mut Frame, area: Rect, actor: &str, theme: Theme) {
        let mut spans = Vec::new();
        let mut width = 0;
        let mut add = |key: &'static str, label: &'static str| {
            let hint = format!(" {label}  ");
            let len = Span::raw(key).width() + Span::raw(&hint).width();
            if width + len + 6 <= area.width as usize {
                spans.push(key.fg(theme.accent).bold());
                spans.push(hint.fg(theme.muted));
                width += len;
            }
        };
        if let Some(hint) = self.response_hint(actor) {
            add("Enter", hint);
        }
        if self.tab == 0 {
            add("n", "new");
            if self
                .current()
                .is_some_and(|row| row["state"] == "assigned" && row["lead"] == actor)
            {
                add("d", "dispatch");
                add("m", "models");
            }
        } else if self.tab == 1 && !self.rows.is_empty() {
            add("a", "ack");
        } else if self.tab == 2 && !self.rows.is_empty() {
            add("Enter", "inspect");
            add("D", "diff");
        }
        add("^P", "commands");
        add("f", "live");
        if !self.rows.is_empty() {
            add("z", "focus");
            add("/", "find");
        }
        add("p", "projects");
        add("t", "theme");
        if !self.expanded(f.area()) {
            add("v", "motion");
        }
        if self.history.len() > 1 {
            add("←→/hl", "history");
        }
        add("1-3/Tab", "tabs");
        if !self.rows.is_empty() {
            add("↑↓/jk", "move");
            add("PgUp/Dn", "scroll");
        }
        add("r", "refresh");
        spans.push("q".fg(theme.accent).bold());
        spans.push(" quit".fg(theme.muted));
        f.render_widget(Line::from(spans).centered(), area);
    }

    pub(super) fn timeline(&self, width: u16, theme: Theme) -> Option<Line<'static>> {
        let selected = self.event_index()?;
        if self.history.len() < 2 {
            return None;
        }
        let capacity = (width.saturating_sub(14) as usize / 3).clamp(3, 17);
        let first = selected
            .saturating_sub(capacity / 2)
            .min(self.history.len().saturating_sub(capacity));
        let end = (first + capacity).min(self.history.len());
        let mut spans = vec![if first > 0 { " … " } else { " ← " }.fg(theme.muted)];
        for (i, event) in self.history[first..end].iter().enumerate() {
            if i > 0 {
                spans.push("──".fg(theme.border));
            }
            let kind = event["kind"].as_str().unwrap_or_default();
            spans.push(if first + i == selected {
                "◆".fg(theme.accent).bold()
            } else {
                "○".fg(theme.tint(kind))
            });
        }
        spans.push(
            if end < self.history.len() {
                " … "
            } else {
                " → "
            }
            .fg(theme.muted),
        );
        Some(Line::from(spans).centered())
    }
}
