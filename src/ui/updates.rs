use super::{Theme, clean, panel};
use crate::update::{self, Release};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{Clear, Paragraph, Wrap},
};
use std::{path::Path, pin::Pin};

pub(super) enum Action {
    Stay,
    Close,
    Install(Release),
}
enum Confirm {
    Install,
    Toggle,
}

type Check = Pin<Box<dyn Future<Output = anyhow::Result<Release>>>>;

pub(super) struct Panel {
    check: Option<Check>,
    release: Option<Release>,
    error: Option<String>,
    confirm: Option<Confirm>,
    auto: bool,
}

// Keep the same check alive across redraws. Closing the panel drops the
// future and its curl child immediately, even when the network is stalled.
pub(super) async fn poll(panel: &mut Option<Panel>) -> anyhow::Result<Release> {
    match panel.as_mut().and_then(|panel| panel.check.as_mut()) {
        Some(check) => check.await,
        None => std::future::pending().await,
    }
}

impl Panel {
    pub fn open(home: &Path) -> Self {
        Self {
            check: Some(Box::pin(update::check())),
            auto: update::automatic(home),
            release: None,
            error: None,
            confirm: None,
        }
    }

    pub fn finish(&mut self, result: anyhow::Result<Release>) {
        self.check = None;
        match result {
            Ok(release) => self.release = Some(release),
            Err(err) => self.error = Some(clean(&err.to_string())),
        }
    }

    fn managed(&self) -> bool {
        self.release.as_ref().is_some_and(Release::managed)
    }
    fn available(&self) -> bool {
        self.managed() && self.release.as_ref().is_some_and(|r| r.available)
    }

    pub fn input(&mut self, code: KeyCode, home: &Path) -> Action {
        use KeyCode::*;
        if let Some(confirm) = self.confirm.take() {
            if code == Char('y') {
                match confirm {
                    Confirm::Install => {
                        if let Some(release) = self.release.take() {
                            return Action::Install(release);
                        }
                    }
                    Confirm::Toggle => match update::set_automatic(home, !self.auto) {
                        Ok(()) => self.auto = !self.auto,
                        Err(err) => self.error = Some(clean(&err.to_string())),
                    },
                }
            }
        } else {
            match code {
                Esc | Char('q') => return Action::Close,
                Char('r') => *self = Self::open(home),
                Char('i') | Enter if self.available() => self.confirm = Some(Confirm::Install),
                Char('a') if self.managed() || self.auto => self.confirm = Some(Confirm::Toggle),
                _ => (),
            }
        }
        Action::Stay
    }

    pub fn draw(&self, f: &mut Frame, theme: Theme) {
        let area = f
            .area()
            .centered(Constraint::Length(58), Constraint::Length(12));
        let block =
            panel("Software update".into(), theme).style(Style::new().fg(theme.fg).bg(theme.bg));
        let inner = block.inner(area).inner(Margin::new(1, 0));
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        let mut lines = vec![
            Line::from(format!("Installed     {}", env!("CARGO_PKG_VERSION"))),
            Line::from(format!(
                "Stable        {}",
                self.release
                    .as_ref()
                    .map(|r| r.latest.to_string())
                    .unwrap_or_else(|| if self.check.is_some() {
                        "Checking GitHub…".into()
                    } else {
                        "Unavailable".into()
                    })
            ))
            .fg(theme.accent),
            Line::from(format!(
                "Auto-update   {}",
                if self.auto { "Enabled" } else { "Off" }
            )),
            Line::default(),
        ];
        let mut actions = Vec::new();
        let text = match self.confirm {
            Some(Confirm::Install) => {
                "Install now? This closes the dashboard and stops the idle daemon. Back up your home before a schema change."
            }
            Some(Confirm::Toggle) if self.auto => "Disable automatic updates?",
            Some(Confirm::Toggle) => {
                "Enable automatic updates? Homebrew will check and upgrade after Ctrl+C twice stops the idle daemon."
            }
            None => {
                if self.available() {
                    actions.push("i install");
                }
                if self.managed() || self.auto {
                    actions.push("a auto-update");
                }
                if self.check.is_none() {
                    actions.push("r retry");
                }
                actions.push("Esc close");
                if let Some(error) = &self.error {
                    error
                } else if let Some(release) = &self.release {
                    if !release.available {
                        "No newer stable release."
                    } else if release.managed() {
                        "A Homebrew upgrade is available."
                    } else {
                        "Update through your original installer.\nhttps://docs.jobctl.systems/install"
                    }
                } else {
                    "Contacting GitHub for the latest stable release."
                }
            }
        };
        lines.extend(text.lines().map(Line::from));
        let [body, foot] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(2)]).areas(inner);
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
        let keys = if self.confirm.is_some() {
            "y confirm   Esc cancel".into()
        } else {
            actions.join("   ")
        };
        f.render_widget(
            Paragraph::new(keys)
                .fg(theme.accent)
                .wrap(Wrap { trim: true }),
            foot,
        );
    }
}
