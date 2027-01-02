use anyhow::{Context, Result};
use ratatui::prelude::*;
use std::{fs, io::Write, os::unix::fs::DirBuilderExt, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    pub bg: Color,
    pub fg: Color,
    pub muted: Color,
    pub border: Color,
    pub selection: Color,
    pub accent: Color,
    pub info: Color,
    pub ok: Color,
    pub warning: Color,
    pub error: Color,
}

const fn palette(name: &'static str, colors: [u32; 10]) -> Theme {
    let [
        bg,
        fg,
        muted,
        border,
        selection,
        accent,
        info,
        ok,
        warning,
        error,
    ] = colors;
    Theme {
        name,
        bg: Color::from_u32(bg),
        fg: Color::from_u32(fg),
        muted: Color::from_u32(muted),
        border: Color::from_u32(border),
        selection: Color::from_u32(selection),
        accent: Color::from_u32(accent),
        info: Color::from_u32(info),
        ok: Color::from_u32(ok),
        warning: Color::from_u32(warning),
        error: Color::from_u32(error),
    }
}

#[rustfmt::skip]
pub const THEMES:&[Theme]=&[
    //                         background, text, muted, border, selection, accent, info, success, warning, error
    palette("Crimson",        [0x101011,0xf1edef,0xaaa4a7,0x40383c,0x2b191e,0xf46b79,0xb7afb5,0x9fb7a7,0xe89fae,0xff526b]),
    palette("Atelier",        [0x141816,0xe9e4d8,0x9a9c90,0x39413b,0x222924,0xc99a76,0x93a7b0,0x9aae97,0xcdae78,0xc9867c]),
    Theme { bg:Color::Reset, fg:Color::Reset, ..palette("Mint",
                             [0x121823,0xe2e8f0,0x8c9bb4,0x3d4c60,0x233848,0x67e8c3,0x8acbff,0x67e8c3,0xffd580,0xff8787]) },
    palette("Tokyo Night",   [0x1a1b26,0xc0caf5,0x98a4ce,0x51597c,0x292e42,0x7aa2f7,0x7dcfff,0x9ece6a,0xe0af68,0xf7768e]),
    palette("Catppuccin Mocha",[0x1e1e2e,0xcdd6f4,0xa6adc8,0x585b70,0x313244,0xcba6f7,0x89dceb,0xa6e3a1,0xf9e2af,0xf38ba8]),
    palette("Dracula",       [0x282a36,0xf8f8f2,0xb0b8dc,0x6272a4,0x44475a,0xff79c6,0x8be9fd,0x50fa7b,0xf1fa8c,0xff6969]),
    palette("Nord",          [0x2e3440,0xeceff4,0xb7c2d5,0x65758c,0x434c5e,0x88c0d0,0x81a1c1,0xa3be8c,0xebcb8b,0xea888e]),
    palette("Gruvbox Dark",  [0x282828,0xebdbb2,0xbdae93,0x665c54,0x3c3836,0xfabd2f,0x83a598,0xb8bb26,0xfe9d55,0xfb7271]),
    palette("Solarized Light",[0xfdf6e3,0x344e56,0x536b73,0x98a49c,0xeee8d5,0x006e74,0x185e9a,0x547100,0x925800,0xbc302c]),
    palette("GitHub Light",  [0xffffff,0x1f2328,0x59636e,0xafb8c1,0xddf4ff,0x0550ae,0x6639ba,0x116329,0x953800,0xcf222e]),
    Theme {name:"Terminal", bg:Color::Reset,fg:Color::Reset,muted:Color::Reset,border:Color::DarkGray,
        selection:Color::Reset,accent:Color::Cyan,info:Color::Blue,ok:Color::Green,warning:Color::Yellow,error:Color::Red},
];

impl Default for Theme {
    fn default() -> Self {
        THEMES[0]
    }
}

fn find(name: &str) -> Option<Theme> {
    let name = name.trim().replace(['-', '_'], " ");
    THEMES
        .iter()
        .copied()
        .find(|t| t.name.eq_ignore_ascii_case(&name))
}

impl Theme {
    pub fn load(home: &Path) -> Self {
        fs::read_to_string(home.join("theme"))
            .ok()
            .and_then(|s| find(&s))
            .unwrap_or_default()
    }

    pub fn save(self, home: &Path) -> Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(home)?;
        let mut temp = tempfile::NamedTempFile::new_in(home)?;
        writeln!(temp, "{}", self.name)?;
        temp.persist(home.join("theme"))
            .context("could not save theme")?;
        Ok(())
    }

    pub fn tint(self, status: &str) -> Color {
        match status {
            "approved" | "submitted" | "answer" => self.ok,
            "failed" | "cancelled" => self.error,
            "blocked" | "question" | "revision" => self.warning,
            "running" | "started" | "watching" => self.accent,
            _ => self.info,
        }
    }

    pub fn active_tab(self) -> Style {
        if self.selection == Color::Reset {
            self.badge()
        } else {
            Style::new().bg(self.selection).fg(self.accent).bold()
        }
    }

    pub fn badge(self) -> Style {
        if self.bg == Color::Reset {
            Style::new().fg(self.accent).bold().reversed()
        } else {
            Style::new().bg(self.accent).fg(self.bg).bold()
        }
    }
}

pub fn command(home: &Path, name: Option<&str>, json: bool) -> Result<()> {
    let selected = if let Some(name) = name {
        let theme = find(name).context("unknown theme. Run `jobctl theme` to list choices.")?;
        theme.save(home)?;
        theme
    } else {
        Theme::load(home)
    };
    if json {
        let names: Vec<_> = THEMES.iter().map(|t| t.name).collect();
        println!(
            "{}",
            serde_json::json!({"theme":selected.name,"available":names})
        );
    } else if name.is_some() {
        println!("Theme saved  ·  {}", selected.name);
    } else {
        for &t in THEMES {
            println!("{} {}", if t == selected { "●" } else { " " }, t.name);
        }
    }
    Ok(())
}

impl tui_markdown::StyleSheet for Theme {
    fn heading(&self, _: u8) -> Style {
        Style::new().fg(self.accent).bold()
    }
    fn code(&self) -> Style {
        Style::new().fg(self.info).bg(self.selection)
    }
    fn link(&self) -> Style {
        Style::new().fg(self.info).underlined()
    }
    fn blockquote(&self) -> Style {
        Style::new().fg(self.muted).italic()
    }
    fn list_marker(&self) -> Style {
        Style::new().fg(self.accent)
    }
    fn table_header(&self) -> Style {
        Style::new().fg(self.accent).bold()
    }
    fn table_border(&self) -> Style {
        Style::new().fg(self.border)
    }
    fn alert(&self, kind: tui_markdown::AlertKind) -> Style {
        use tui_markdown::AlertKind::*;
        Style::new().fg(match kind {
            Note => self.info,
            Tip => self.ok,
            Important => self.accent,
            Warning => self.warning,
            Caution => self.error,
        })
    }
}
