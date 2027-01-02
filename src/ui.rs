mod chrome;
mod diff;
mod inspector;
mod launch;
mod live;
mod models;
mod motion;
mod palette;
mod picker;
mod updates;
mod workspace;
use crate::Scope;
use palette::Palette;
use workspace::Workspace;
mod respond;
use crate::theme::Theme;
use crate::{
    Command, Request, daemon,
    output::{clean, field},
};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures_core::Stream;
use launch::{Launcher, Outcome};
use picker::Picker;
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, List, ListItem, ListState, Paragraph, Wrap},
};
use respond::Response;
use serde_json::Value;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::io::AsyncReadExt;

const TABS: [&str; 3] = ["Board", "Inbox", "Runs"];

// Cursors are byte offsets kept on UTF-8 boundaries, including after a paste.
fn edit(value: &mut String, cursor: &mut usize, key: KeyEvent, limit: usize) -> Result<()> {
    use KeyCode::*;
    let previous = || {
        value[..*cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    };
    match key.code {
        Home => *cursor = 0,
        End => *cursor = value.len(),
        Left => *cursor = previous(),
        Right => *cursor += value[*cursor..].chars().next().map_or(0, char::len_utf8),
        Backspace => {
            let prev = previous();
            value.drain(prev..*cursor);
            *cursor = prev;
        }
        Delete if *cursor < value.len() => {
            value.remove(*cursor);
        }
        Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            value.clear();
            *cursor = 0;
        }
        Char(c)
            if !c.is_control()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            anyhow::ensure!(value.len() + c.len_utf8() <= limit, "Field too long");
            value.insert(*cursor, c);
            *cursor += c.len_utf8();
        }
        _ => {}
    }
    Ok(())
}

// Events are immutable. Keep one visible page, bounded by the terminal size.
struct ReportPage {
    id: i64,
    theme: Theme,
    scroll: u16,
    cells: Buffer,
}

#[derive(Default)]
struct App {
    update: Option<updates::Panel>,
    install: Option<crate::update::Release>,
    stopped: bool,
    report: Option<ReportPage>,
    workspace: Workspace,
    capacity: crate::store::Capacity,
    palette: Option<Palette>,
    diff: Option<diff::Diff>,
    inspector: Option<inspector::Inspector>,
    theme: Theme,
    paused: bool,
    live: Option<live::Monitor>,
    picker: Option<Picker>,
    launcher: Option<Launcher>,
    pick_only: bool,
    response: Option<Response>,
    notice: Option<String>,
    tab: usize,
    unread: usize,
    rows: Vec<Value>,
    list: ListState,
    board_cursor: Option<i64>,
    history: Vec<Value>,
    event: Value,
    scroll: u16,
    preview_height: u16,
    pending_g: bool,
    filter: String,
    editing: bool,
}

impl App {
    fn save_layout(&mut self, home: &Path) {
        if self.workspace.prefs.save(home).is_err() {
            self.notice = Some("Layout changed for this session only. Check JOBCTL_HOME.".into());
        }
    }

    fn current(&self) -> Option<&Value> {
        self.list.selected().and_then(|i| self.rows.get(i))
    }

    fn key(&self) -> Option<i64> {
        self.current()?[if self.tab == 1 { "event_id" } else { "task_id" }].as_i64()
    }

    fn select(&mut self, index: usize) {
        self.list.select(if self.rows.is_empty() {
            None
        } else {
            Some(index.min(self.rows.len() - 1))
        });
        self.event = Value::Null;
        self.history.clear();
        self.scroll = 0;
    }

    fn replace(&mut self, mut rows: Vec<Value>) {
        let key = self.key();
        let query = self.filter.to_lowercase();
        if !query.is_empty() {
            rows.retain(|row| {
                row.as_object().is_some_and(|o| {
                    o.values()
                        .any(|v| v.to_string().to_lowercase().contains(&query))
                })
            });
        }
        let id = if self.tab == 1 { "event_id" } else { "task_id" };
        let same = key.and_then(|k| rows.iter().position(|row| row[id] == k));
        self.rows = rows;
        if let Some(index) = same {
            self.list.select(Some(index));
        } else {
            self.select(self.list.selected().unwrap_or(0));
        }
    }

    fn switch(&mut self, tab: usize) {
        *self = Self {
            workspace: std::mem::take(&mut self.workspace),
            theme: self.theme,
            paused: self.paused,
            tab,
            ..Self::default()
        };
    }

    fn event_index(&self) -> Option<usize> {
        self.history
            .iter()
            .position(|e| e["event_id"] == self.event["event_id"])
    }

    async fn refresh(&mut self, client: &Client<'_>) -> Result<()> {
        self.refresh_since(client, None).await
    }

    async fn refresh_since(&mut self, client: &Client<'_>, since: Option<i64>) -> Result<()> {
        if let Some(monitor) = &mut self.live {
            monitor.refresh(client).await?;
            return Ok(());
        }
        let data: workspace::Snapshot = serde_json::from_value(
            client
                .call(Command::Workspace {
                    since,
                    tab: self.tab,
                    scope: self.workspace.scope.clone(),
                })
                .await?,
        )?;
        self.unread = data.unread;
        self.capacity = data.capacity;
        self.workspace.update(data.groups);
        self.board_cursor = data.cursor;
        let Some(rows) = data.rows else { return Ok(()) };
        self.replace(rows);
        self.preview(client).await
    }

    async fn preview(&mut self, client: &Client<'_>) -> Result<()> {
        let Some(key) = self.key() else { return Ok(()) };
        if self.tab == 2 {
            return Ok(());
        }
        let id = if self.tab == 0 {
            let latest = self
                .event_index()
                .is_none_or(|i| i + 1 == self.history.len());
            let after = self
                .history
                .last()
                .and_then(|e| e["event_id"].as_i64())
                .unwrap_or(0);
            let tail = client.list(Command::History { task: key, after }).await?;
            // Older daemons ignore the cursor and return a complete history.
            self.history.extend(
                tail.into_iter()
                    .filter(|e| e["event_id"].as_i64().is_some_and(|id| id > after)),
            );
            if !latest {
                return Ok(());
            }
            self.history
                .last()
                .and_then(|row| row["event_id"].as_i64())
                .context("task has no events")?
        } else {
            key
        };
        self.read(client, id).await
    }

    async fn read(&mut self, client: &Client<'_>, id: i64) -> Result<()> {
        if self.event["event_id"] != id {
            self.event = client.call(Command::Read { event: id }).await?;
            self.scroll = 0;
        }
        Ok(())
    }

    // Translate only after editable fields have handled the key literally.
    fn navigation(&mut self, key: KeyEvent) -> Option<KeyCode> {
        use KeyCode::*;
        let prefix = std::mem::take(&mut self.pending_g);
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                Char('s') => Some(Char('s')),
                Char('d' | 'f') => Some(PageDown),
                Char('u' | 'b') => Some(PageUp),
                _ => None,
            };
        }
        Some(match key.code {
            Char('g') if !prefix => {
                self.pending_g = true;
                return None;
            }
            Char('t') if prefix => Tab,
            Char('T') if prefix => BackTab,
            Char('h') => Left,
            Char('j') => Down,
            Char('k') => Up,
            Char('l') => Right,
            code => code,
        })
    }

    async fn input(&mut self, client: &Client<'_>, key: KeyEvent) -> Result<bool> {
        use KeyCode::*;
        self.notice = None;
        if let Some(mut panel) = self.update.take() {
            match panel.input(key.code, client.home) {
                updates::Action::Stay => self.update = Some(panel),
                updates::Action::Close => (),
                updates::Action::Install(release) => {
                    self.install = Some(release);
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        let overlay = match (&mut self.inspector, &mut self.diff) {
            (Some(view), _) => Some(view.input(client, key.code).await),
            (_, Some(view)) => Some(view.input(client, key.code).await),
            _ => None,
        };
        if let Some(result) = overlay {
            match result {
                Ok(None) => (),
                Ok(Some(message)) => {
                    self.diff = None;
                    self.inspector = None;
                    self.notice = (!message.is_empty()).then_some(message);
                }
                Err(e) => {
                    self.diff = None;
                    self.inspector = None;
                    self.notice = Some(clean(&e.to_string()));
                }
            }
            return Ok(true);
        }
        if let Some(form) = &mut self.response {
            match form.input(client, key).await {
                respond::Outcome::Editing => (),
                respond::Outcome::Cancelled => self.response = None,
                respond::Outcome::Sent(notice) => {
                    self.response = None;
                    self.notice = Some(notice);
                    self.refresh(client).await?;
                }
            }
            return Ok(true);
        }
        if let Some(launcher) = &mut self.launcher {
            match launcher.input(client, key).await {
                Outcome::Editing => (),
                Outcome::Cancelled if self.pick_only => return Ok(false),
                Outcome::Cancelled => self.launcher = None,
                Outcome::Queued(_, _) if self.pick_only => return Ok(false),
                Outcome::Queued(id, scope) => {
                    // The user may have edited the prefilled project or worker.
                    if let Some(scope) = scope {
                        if self.workspace.scope.project.is_some() {
                            self.workspace.scope.project = scope.project;
                        }
                        if self.workspace.scope.worker.is_some() {
                            self.workspace.scope.worker = scope.worker;
                        }
                    }
                    self.switch(0);
                    self.refresh(client).await?;
                    if let Some(index) = self.rows.iter().position(|r| r["task_id"] == id) {
                        self.select(index);
                        self.preview(client).await?;
                    }
                    self.notice = Some(format!("Queued #{id}  ·  3 Runs for worktree"));
                }
            }
            return Ok(true);
        }
        if let Some(picker) = &mut self.picker {
            if picker.input(key.code, client.home, &mut self.theme) {
                self.picker = None;
            }
            return Ok(true);
        }
        if self.editing {
            match key.code {
                Esc => {
                    self.filter.clear();
                    self.editing = false
                }
                Enter => self.editing = false,
                Backspace => {
                    self.filter.pop();
                }
                Char(c) if !c.is_control() => self.filter.push(c),
                _ => return Ok(true),
            }
            self.refresh(client).await?;
            return Ok(true);
        }
        if self.workspace.choosing() {
            if key.code == Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) {
                self.workspace.input(Esc);
            } else {
                if self.workspace.input(key.code) {
                    self.switch(self.tab);
                    self.refresh(client).await?;
                }
                return Ok(true);
            }
        }
        let code = if let Some(mut palette) = self.palette.take() {
            match palette.input(self, &client.actor, key) {
                None => {
                    self.palette = Some(palette);
                    return Ok(true);
                }
                Some(Esc) => return Ok(true),
                Some(code) => code,
            }
        } else if key.code == Char(':')
            || (key.code == Char('p') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            self.pending_g = false;
            self.palette = Some(Palette::default());
            return Ok(true);
        } else if let Some(code) = self.navigation(key) {
            code
        } else {
            return Ok(true);
        };
        if code == Char('U') {
            self.update = Some(updates::Panel::open(client.home));
            return Ok(true);
        }
        if code == Char('?') {
            self.palette = Some(Palette::help());
            return Ok(true);
        }
        if self.live.is_some() && matches!(code, Char('1'..='3')) {
            self.live = None;
        }
        if let Some(live) = &mut self.live {
            match code {
                Char('q') => return Ok(false),
                Char('v') => self.paused = !self.paused,
                Char('f') | Esc => {
                    self.live = None;
                    self.refresh(client).await?;
                }
                Char('r') => live.refresh(client).await?,
                _ => live.navigate(code),
            }
            return Ok(true);
        }
        let step = match key.code {
            Char('d' | 'u') => self.preview_height.div_ceil(2).max(1),
            Char('f' | 'b') => self.preview_height.max(1),
            _ => 6,
        };
        match code {
            Char('q') => return Ok(false),
            Enter if self.tab == 2 => {
                if let Some(task) = self.key() {
                    match inspector::Inspector::open(client, task).await {
                        Ok(view) => self.inspector = Some(view),
                        Err(e) => self.notice = Some(clean(&e.to_string())),
                    }
                }
                return Ok(true);
            }
            Enter => {
                if self.response_hint(&client.actor).is_some() {
                    self.response = Response::new(&self.event);
                } else {
                    self.notice = Some("No action for this event".into());
                }
                return Ok(true);
            }
            Char('p') => {
                self.workspace.open();
                return Ok(true);
            }
            Char('s') => {
                self.workspace.prefs.collapsed = !self.workspace.prefs.collapsed;
                self.notice = Some(
                    if self.workspace.prefs.collapsed {
                        "Sidebar hidden"
                    } else {
                        "Sidebar enabled on wide screens"
                    }
                    .into(),
                );
                self.save_layout(client.home);
                return Ok(true);
            }
            Char('z') => {
                self.workspace.prefs.focus = !self.workspace.prefs.focus;
                if self.rows.is_empty() && self.workspace.prefs.focus {
                    self.notice = Some("Focus enabled when a row is selected".into());
                }
                self.save_layout(client.home);
                return Ok(true);
            }
            Char('D') => {
                if let Some(task) = self.current().and_then(|row| row["task_id"].as_i64()) {
                    match diff::Diff::open(client, task).await {
                        Ok(view) => self.diff = Some(view),
                        Err(e) => self.notice = Some(clean(&e.to_string())),
                    }
                }
                return Ok(true);
            }
            Char('n') => {
                self.launcher = Some(Launcher::scoped(&self.workspace.scope));
                return Ok(true);
            }
            Char('d' | 'm') if self.tab == 0 => {
                match self
                    .current()
                    .context("Select an assigned task to dispatch")
                    .and_then(|row| Launcher::existing(row, &client.actor))
                {
                    Ok(mut form) => {
                        if code == Char('m')
                            && let Err(e) = form.models(client, true).await
                        {
                            self.notice = Some(clean(&e.to_string()));
                            return Ok(true);
                        }
                        self.launcher = Some(form)
                    }
                    Err(err) => self.notice = Some(err.to_string()),
                }
                return Ok(true);
            }
            Char('f') => {
                let mut live = live::Monitor::default();
                match live.refresh(client).await {
                    Ok(()) => self.live = Some(live),
                    Err(err) => self.notice = Some(err.to_string()),
                }
                return Ok(true);
            }
            Char('v') => {
                self.paused = !self.paused;
                return Ok(true);
            }
            Char('t') => {
                self.picker = Some(Picker::new(self.theme));
                return Ok(true);
            }
            Esc if self.workspace.prefs.focus => {
                self.workspace.prefs.focus = false;
                self.save_layout(client.home);
                return Ok(true);
            }
            Esc if self.filter.is_empty() && self.workspace.scope.project.is_some() => {
                self.workspace.scope = Scope::default();
                self.switch(self.tab);
            }
            Esc if self.filter.is_empty() => return Ok(false),
            Esc => self.filter.clear(),
            Char('/') => {
                self.editing = true;
                return Ok(true);
            }
            Tab => self.switch((self.tab + 1) % 3),
            BackTab => self.switch((self.tab + 2) % 3),
            Char(n @ '1'..='3') => self.switch((n as u8 - b'1') as usize),
            Down | Up | Char('g' | 'G') => {
                let index = self.list.selected().unwrap_or(0);
                let next = match code {
                    Down => index + 1,
                    Up => index.saturating_sub(1),
                    Char('G') => self.rows.len().saturating_sub(1),
                    _ => 0,
                };
                if next != index && next < self.rows.len() {
                    self.select(next);
                    self.preview(client).await?;
                }
                return Ok(true);
            }
            Left | Right if self.tab == 0 => {
                if let Some(i) = self.event_index() {
                    let i = if code == Left {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(self.history.len() - 1)
                    };
                    self.read(
                        client,
                        self.history[i]["event_id"]
                            .as_i64()
                            .context("missing event ID")?,
                    )
                    .await?;
                }
                return Ok(true);
            }
            PageDown | Char(' ') => {
                self.scroll = self.scroll.saturating_add(step);
                return Ok(true);
            }
            PageUp => {
                self.scroll = self.scroll.saturating_sub(step);
                return Ok(true);
            }
            Home => {
                self.scroll = 0;
                return Ok(true);
            }
            Char('a') if self.tab == 1 => {
                if let Some(event) = self.key() {
                    client.call(Command::Ack { event }).await?;
                }
            }
            Char('r') => (),
            _ => return Ok(true),
        }
        self.refresh(client).await?;
        Ok(true)
    }
}

struct Client<'a> {
    auto_start: bool,
    home: &'a Path,
    actor: String,
}

impl Client<'_> {
    async fn call(&self, command: Command) -> Result<Value> {
        daemon::call(
            self.home,
            Request {
                actor: self.actor.clone(),
                command,
            },
            self.auto_start,
        )
        .await
    }
    async fn list(&self, command: Command) -> Result<Vec<Value>> {
        Ok(serde_json::from_value(self.call(command).await?)?)
    }
}

struct ShutdownNotice {
    deadline: Instant,
    error: Option<String>,
}

impl ShutdownNotice {
    fn draw(&self, frame: &mut Frame, theme: Theme) {
        let area = frame.area();
        let row = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
        let message = self
            .error
            .as_deref()
            .unwrap_or("Ctrl+C again to stop daemon and exit");
        frame.render_widget(ratatui::widgets::Clear, row);
        frame.render_widget(
            Paragraph::new(message)
                .centered()
                .reversed()
                .fg(theme.accent),
            row,
        );
    }
}

pub async fn run(home: &Path, actor: String, fullscreen: bool, auto_start: bool) -> Result<()> {
    run_inner(home, actor, fullscreen, auto_start, None).await
}

pub async fn pick(
    home: &Path,
    actor: String,
    auto_start: bool,
    task: i64,
    repo: &Path,
) -> Result<()> {
    run_inner(home, actor, false, auto_start, Some((task, repo))).await
}

async fn run_inner(
    home: &Path,
    actor: String,
    fullscreen: bool,
    auto_start: bool,
    pick: Option<(i64, &Path)>,
) -> Result<()> {
    let mut client = Client {
        home,
        actor,
        auto_start,
    };
    let mut app = App {
        workspace: Workspace::load(home),
        theme: Theme::load(home),
        live: fullscreen.then(live::Monitor::default),
        paused: std::env::var_os("JOBCTL_NO_MOTION").is_some(),
        ..App::default()
    };
    let mut updates = daemon::subscribe(home, &client.actor, auto_start).await?;
    // An open dashboard should respect an explicit stop from another client.
    client.auto_start = false;
    app.refresh(&client).await?;
    if let Some((task, repo)) = pick {
        let row = client.call(Command::Inspect { task }).await?;
        let mut form = Launcher::existing(&row, &client.actor)?;
        form.repository(repo)?;
        form.models(&client, true).await?;
        app.pick_only = true;
        app.launcher = Some(form);
    }
    let mut terminal = ratatui::try_init()?;
    let result = async {
        crossterm::execute!(
            std::io::stdout(),
            event::EnableBracketedPaste,
            event::EnableFocusChange
        )?;
        event_loop(&mut terminal, &mut app, &client, &mut updates).await
    }
    .await;
    let _ = crossterm::execute!(
        std::io::stdout(),
        event::DisableFocusChange,
        event::DisableBracketedPaste
    );
    ratatui::restore();
    result?;
    crate::update::after_dashboard(
        home,
        &client.actor,
        app.install,
        app.stopped && !app.pick_only,
    )
    .await
}

async fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    client: &Client<'_>,
    updates: &mut tokio::net::UnixStream,
) -> Result<()> {
    let mut previous = Instant::now();
    let mut screen = motion::Screen::default();
    let mut focused = true;
    let mut shutdown: Option<ShutdownNotice> = None;
    let mut events = event::EventStream::new();
    let mut signals = [0u8; 128];
    let mut notice_until = None;
    loop {
        let now = Instant::now();
        if focused {
            screen.advance(now.duration_since(previous));
        }
        previous = now;
        shutdown = shutdown.filter(|notice| now < notice.deadline);
        terminal.draw(|frame| {
            screen.render(frame, app, &client.actor);
            if let Some(panel) = &app.update {
                panel.draw(frame, app.theme);
            }
            if let Some(notice) = &shutdown {
                notice.draw(frame, app.theme);
            }
        })?;
        let wake = screen
            .interval()
            .filter(|_| focused)
            .map(|d| now + d)
            .into_iter()
            .chain(shutdown.as_ref().map(|n| n.deadline))
            .chain(notice_until)
            .min();
        // Wait for terminal input and daemon writes concurrently. With no
        // animation or transient notice, there is no timer to wake an idle UI.
        let next_key = std::future::poll_fn(|cx| std::pin::Pin::new(&mut events).poll_next(cx));
        let input = tokio::select! {
            result = updates::poll(&mut app.update) => {
                if let Some(panel) = &mut app.update {
                    panel.finish(result);
                }
                screen.invalidate();
                continue;
            }
            n = updates.read(&mut signals) => {
                if n? == 0 { break; }
                screen.invalidate();
                app.refresh_since(client, app.board_cursor).await?;
                continue;
            }
            _ = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending().await,
                }
            } => {
                if notice_until.is_some_and(|t| Instant::now() >= t) {
                    notice_until = None;
                    app.notice = None;
                    screen.invalidate();
                }
                continue;
            }
            event = next_key => event.context("terminal input closed")??,
        };
        screen.invalidate();
        match input {
            Event::FocusLost => {
                app.pending_g = false;
                shutdown = None;
                focused = false;
            }
            Event::FocusGained => focused = true,
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                let previous_notice = shutdown.take();
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    app.pending_g = false;
                    let now = Instant::now();
                    let confirmed =
                        previous_notice.is_some_and(|n| n.error.is_none() && now < n.deadline);
                    shutdown = Some(if confirmed {
                        match client
                            .call(Command::Daemon {
                                action: crate::DaemonAction::Stop,
                            })
                            .await
                        {
                            Ok(_) => {
                                app.stopped = true;
                                break;
                            }
                            Err(e) => ShutdownNotice {
                                deadline: Instant::now() + Duration::from_secs(4),
                                error: Some(clean(&e.to_string())),
                            },
                        }
                    } else {
                        ShutdownNotice {
                            deadline: now + Duration::from_secs(2),
                            error: None,
                        }
                    });
                    continue;
                }
                let size = terminal.size()?;
                if size.width < 42 || size.height < 13 {
                    if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
                        break;
                    }
                } else {
                    if !app.input(client, key).await? {
                        break;
                    }
                    notice_until = app
                        .notice
                        .as_ref()
                        .map(|_| Instant::now() + Duration::from_secs(2));
                }
            }
            Event::Paste(text) => {
                app.pending_g = false;
                shutdown = None;
                if let Some(palette) = &mut app.palette {
                    palette.paste(&text);
                } else if let Some(form) = &mut app.response {
                    form.paste(&text);
                } else if let Some(form) = &mut app.launcher {
                    form.paste(&text);
                } else if app.editing {
                    app.filter.extend(text.chars().filter(|c| !c.is_control()));
                    app.refresh(client).await?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

fn item(row: &Value, tab: usize, theme: Theme) -> ListItem<'static> {
    let get = |k| field(row, k);
    let status = if let Some(ids) = row["waiting_on"].as_str() {
        format!("waiting for {ids}")
    } else {
        get(["state", "kind", "phase"][tab])
    };
    let id = if tab == 1 {
        format!("E{}", get("event_id"))
    } else {
        format!("#{}", get("task_id"))
    };
    let mut detail = match tab {
        0 => format!("{}  ·  {}", get("project"), get("worker")),
        1 => format!("#{}  ·  {}", get("task_id"), get("sender")),
        _ => format!("{}  {}", get("backend"), get("model")),
    };
    if let Some(check) = row["check_status"].as_str() {
        let checked = field(row, "check_commit");
        let sha = checked.get(..10).unwrap_or(&checked);
        detail = if sha.is_empty() {
            format!("checks {check} · {detail}")
        } else {
            format!("checks {check} {sha} · {detail}")
        };
    }
    let title = get(if tab == 2 { "branch" } else { "title" });
    let color = theme.tint(&status);
    ListItem::new(vec![
        Line::from(vec![format!("{id}  ").fg(theme.muted), title.bold()]),
        Line::from(vec![
            match status.as_str() {
                "approved" => "✓ ",
                "submitted" => "◆ ",
                "blocked" | "question" => "? ",
                "failed" | "cancelled" => "× ",
                "assigned" => "○ ",
                _ => "● ",
            }
            .fg(color),
            status.fg(color),
            format!("  {detail}").fg(theme.muted),
        ]),
        Line::default(),
    ])
}

fn panel(title: String, theme: Theme) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border))
        .title(format!(" {title} ").fg(theme.fg).bold())
        .padding(ratatui::widgets::Padding::horizontal(1))
}

impl App {
    fn response_hint(&self, actor: &str) -> Option<&'static str> {
        if self.event["recipient"] != actor
            || self.tab == 2
            || (self.tab == 0 && self.history.last()?["event_id"] != self.event["event_id"])
        {
            return None;
        }
        match self.event["kind"].as_str()? {
            "submitted" => Some("review"),
            "question" | "failed" | "cancelled" => Some("answer"),
            _ => None,
        }
    }

    fn draw(&mut self, f: &mut Frame, actor: &str, phase: f32) -> Option<motion::Animation> {
        let theme = self
            .picker
            .as_ref()
            .and_then(Picker::preview)
            .unwrap_or(self.theme);
        let area = f.area();
        f.render_widget(Block::default().fg(theme.fg).bg(theme.bg), area);
        if area.width < 42 || area.height < 13 {
            f.render_widget(
                Paragraph::new("Resize to 42×13 or larger · q quits").fg(theme.muted),
                area,
            );
            return None;
        }
        if let Some(view) = &self.inspector {
            view.draw(f, theme, actor);
            return None;
        }
        if let Some(view) = &mut self.diff {
            view.draw(f, theme);
            return None;
        }
        if let Some(live) = &mut self.live {
            let graph = live.draw(f, theme, self.paused);
            if self.paused || self.palette.is_some() {
                graph.paint(f.buffer_mut(), phase);
                if let Some(palette) = &self.palette {
                    palette.draw(self, f, actor, theme);
                }
                return None;
            }
            return Some(motion::Animation::Graph(graph));
        }
        let focus = self.workspace.prefs.focus && self.current().is_some() && !self.editing;
        let pinned = !focus && self.workspace.pinned(area);
        let main = if pinned {
            let [side, main] =
                Layout::horizontal([Constraint::Length(28), Constraint::Fill(1)]).areas(area);
            self.workspace.draw(f, side, theme);
            main
        } else {
            area
        };
        let expanded = self.expanded(main);
        let [head, body, foot] = Layout::vertical([
            Constraint::Length(if focus {
                1
            } else if expanded {
                5
            } else {
                2
            }),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(main);
        let mut animation = None;
        if focus {
            let row = self.current().unwrap();
            let title = field(row, if self.tab == 2 { "branch" } else { "title" });
            let context = format!(
                "  {}{}  ·  {}",
                TABS[self.tab],
                self.workspace.label(),
                title
            );
            f.render_widget(
                Line::from(vec![Span::styled(" Focus ", theme.badge()), context.bold()]),
                head,
            );
            self.detail(f, body, theme);
        } else {
            let mut ribbon = self.header(f, head, theme, actor, body);
            if self.empty() && self.workspace.scope.project.is_some() {
                f.render_widget(
                    Line::from(format!("Scope{}  ·  p switch", self.workspace.label()))
                        .centered()
                        .fg(theme.muted),
                    Rect::new(head.x, head.bottom() - 1, head.width, 1),
                );
            }
            if !self.empty() {
                self.panes(f, body, theme, main.width >= 94, &mut ribbon);
            }
            if !self.paused
                && self.notice.is_none()
                && !self.editing
                && self.picker.is_none()
                && self.launcher.is_none()
                && self.response.is_none()
                && self.palette.is_none()
                && !self.workspace.choosing()
            {
                animation = Some(motion::Animation::Ribbon(ribbon));
            } else {
                ribbon.paint(f.buffer_mut(), phase);
            }
        }
        let help = if let Some(notice) = &self.notice {
            notice.clone()
        } else if let Some(form) = &self.response {
            form.help().to_string()
        } else if self.launcher.as_ref().is_some_and(Launcher::reviewing) {
            "Only committed files enter the worktree".to_string()
        } else if self.launcher.is_some() {
            "↑↓ field   ←→ edit / choose   Ctrl+U clear".to_string()
        } else if let Some(picker) = &self.picker {
            picker
                .preview()
                .map(|t| format!("Preview  ·  {}", t.name))
                .unwrap_or_default()
        } else if self.editing {
            "Type to filter   Enter apply   Esc clear".to_string()
        } else if focus {
            "z restore   jk move   ^P commands   q quit".to_string()
        } else if self.workspace.choosing() {
            "↑↓ select   Enter apply   Esc cancel".to_string()
        } else {
            self.shortcuts(f, foot, actor, theme);
            String::new()
        };
        if !help.is_empty() {
            f.render_widget(Line::from(help).fg(theme.muted).centered(), foot);
        }
        if let Some(picker) = &self.picker {
            picker.draw(f, self.theme);
        }
        if let Some(form) = &mut self.launcher {
            form.draw(f, theme);
        }
        if let Some(form) = &mut self.response {
            form.draw(f, theme);
        }
        if self.workspace.choosing() && !pinned {
            self.workspace.draw(
                f,
                area.centered(Constraint::Length(48), Constraint::Length(22)),
                theme,
            );
        }
        if let Some(palette) = &self.palette {
            palette.draw(self, f, actor, theme);
        }
        animation
    }

    fn panes(
        &mut self,
        f: &mut Frame,
        body: Rect,
        theme: Theme,
        wide: bool,
        ribbon: &mut motion::Ribbon,
    ) {
        let [left, right] = if wide {
            Layout::horizontal([Constraint::Percentage(43), Constraint::Fill(1)])
                .spacing(2)
                .areas(body)
        } else {
            Layout::vertical([
                Constraint::Length(if body.height >= 18 { 8 } else { 5 }),
                Constraint::Fill(1),
            ])
            .areas(body)
        };
        let count = self.rows.len();
        let label = match self.tab {
            0 => "Tasks",
            1 => "Unread",
            _ => "Workers",
        };
        let filter = if self.editing || !self.filter.is_empty() {
            format!("   /{}{}", self.filter, if self.editing { "▏" } else { "" })
        } else {
            String::new()
        };
        let scope = self.workspace.label();
        let border = panel(format!("{label}  {count}{filter}{scope}"), theme)
            .border_style(Style::new().fg(theme.accent));
        let inner = border.inner(left);
        if self.rows.is_empty() {
            let msg = if self.filter.is_empty() {
                "Nothing to filter"
            } else {
                "No matches"
            };
            f.render_widget(Paragraph::new(msg).fg(theme.muted).block(border), left);
        } else {
            // Reverse video turns each status foreground into a different background.
            // Accent the title and marker, leaving native status colors intact.
            let selected = self.list.selected();
            let items = self.rows.iter().enumerate().map(|(index, row)| {
                let entry = item(row, self.tab, theme);
                if selected == Some(index) {
                    entry.fg(theme.accent)
                } else {
                    entry
                }
            });
            let list = List::new(items).block(border).highlight_symbol("▌ ");
            f.render_stateful_widget(list, left, &mut self.list);
            // Each item spans title, metadata and a spacer. Ratatui adjusts the offset on render.
            for (i, row) in self
                .rows
                .iter()
                .skip(self.list.offset())
                .take(inner.height as usize / 3)
                .enumerate()
            {
                let y = inner.y + i as u16 * 3;
                if Some(self.list.offset() + i) == selected {
                    // Keep the spacer between tasks clear, including on native terminal palettes.
                    f.buffer_mut().set_style(
                        Rect::new(inner.x, y, inner.width, 2),
                        Style::new().bg(theme.selection),
                    );
                }
                if self.is_active(row) {
                    ribbon.workers.push(Position::new(inner.x + 2, y + 1));
                }
            }
        }
        self.detail(f, right, theme);
    }

    fn detail(&mut self, f: &mut Frame, area: Rect, theme: Theme) {
        let Some(row) = self.current() else {
            let tip = "Esc clears the filter.";
            f.render_widget(
                Paragraph::new(tip)
                    .wrap(Wrap { trim: false })
                    .fg(theme.muted)
                    .block(panel("Details".into(), theme)),
                area,
            );
            return;
        };
        let mut lines = vec![];
        let title = if self.tab == 2 {
            for key in [
                "phase", "backend", "branch", "worktree", "base", "session", "model", "repo",
            ] {
                let mut value = field(row, key);
                if value.is_empty() {
                    value = if key == "model" { "default" } else { "pending" }.into()
                }
                lines.push(Line::from(vec![
                    format!("{key:<10}").fg(theme.muted),
                    if key == "phase" {
                        let color = theme.tint(&value);
                        value.fg(color)
                    } else {
                        value.into()
                    },
                ]));
            }
            format!("Run  #{}", row["task_id"])
        } else {
            let e = &self.event;
            let kind = field(e, "kind");
            let route = format!("{} → {}", field(e, "sender"), field(e, "recipient"));
            let event = kind.clone().fg(theme.tint(&kind)).bold();
            if area.width < 50 {
                lines.push(Line::from(vec![event, "  ".into(), route.into()]));
            } else {
                lines.push(Line::from(vec!["event     ".fg(theme.muted), event]));
                lines.push(Line::from(vec!["route     ".fg(theme.muted), route.into()]));
            }
            let time = field(e, "created_at");
            let utc = time
                .get(..19)
                .map(|stamp| format!("{} UTC", stamp.replace('T', " ")))
                .unwrap_or(time);
            lines.push(Line::from(vec!["time      ".fg(theme.muted), utc.into()]));
            lines.push(Line::default());
            let position = self
                .event_index()
                .map(|i| format!("    {} / {}", i + 1, self.history.len()))
                .unwrap_or_default();
            format!("Task #{}   E{}{position}", e["task_id"], e["event_id"])
        };
        let mut border = panel(title, theme);
        if let Some(history) = self.timeline(area.width, theme) {
            border = border.title_bottom(history);
        }
        let inner = border.inner(area);
        self.preview_height = inner.height;
        f.render_widget(border, area);
        let event_id = self.event["event_id"].as_i64();
        if let Some(page) = &self.report
            && event_id == Some(page.id)
            && page.theme == theme
            && page.scroll == self.scroll
            && page.cells.area == inner
        {
            let target = f.buffer_mut();
            for pos in inner.positions() {
                target[pos].clone_from(&page.cells[pos]);
            }
            return;
        }
        let text = clean(self.event["body"].as_str().unwrap_or_default());
        let options = tui_markdown::Options::new(theme).table_width(inner.width);
        lines.extend(tui_markdown::from_str_with_options(&text, &options).lines);
        let view = Paragraph::new(lines).wrap(Wrap { trim: false });
        let max = view
            .line_count(inner.width)
            .saturating_sub(inner.height.into());
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        f.render_widget(view.scroll((self.scroll, 0)), inner);
        self.report = event_id.map(|id| {
            let mut cells = Buffer::empty(inner);
            let frame = f.buffer_mut();
            for pos in inner.positions() {
                cells[pos].clone_from(&frame[pos]);
            }
            ReportPage {
                id,
                theme,
                scroll: self.scroll,
                cells,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| {
            motion::Screen::default().render(f, app, "lead");
        })
        .unwrap();
        term.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    fn terminal_theme() -> Theme {
        *crate::theme::THEMES
            .iter()
            .find(|t| t.name == "Terminal")
            .unwrap()
    }

    #[test]
    fn terminal_selection_keeps_status_colors_and_follows_focus() {
        let theme = terminal_theme();
        let row = |status: &str| {
            json!({
                "task_id":1, "event_id":1, "title":"Audit", "branch":"Audit",
                "state":status, "kind":status, "phase":status
            })
        };
        for tab in 0..TABS.len() {
            let mut app = App {
                theme,
                tab,
                ..App::default()
            };
            app.replace(vec![row("assigned"), row("submitted")]);
            for width in [80, 132] {
                let mut term = Terminal::new(TestBackend::new(width, 24)).unwrap();
                for selected in [0, 1] {
                    app.select(selected);
                    term.draw(|f| {
                        motion::Screen::default().render(f, &mut app, "lead");
                    })
                    .unwrap();
                    let buf = term.backend().buffer();
                    for (index, color) in [theme.info, theme.ok].into_iter().enumerate() {
                        let y = 6 + index as u16 * 3;
                        let focused = index == selected;
                        let title_color = if focused { theme.accent } else { theme.fg };
                        assert_eq!(buf[(2, y)].symbol(), if focused { "▌" } else { " " });
                        assert_eq!(buf[(2, y)].fg, title_color);
                        assert_eq!(buf[(8, y)].fg, title_color);
                        assert_eq!(buf[(4, y + 1)].fg, color);
                        assert_eq!(buf[(6, y + 1)].fg, color);
                        // Title, status, metadata and blank separator share the terminal background.
                        for pos in [(8, y), (4, y + 1), (6, y + 1), (18, y + 1), (8, y + 2)] {
                            assert!(!buf[pos].modifier.contains(Modifier::REVERSED));
                            assert_eq!(buf[pos].bg, Color::Reset);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn terminal_picker_keeps_swatches_visible() {
        let theme = terminal_theme();
        let mut app = App {
            theme,
            picker: Some(Picker::new(theme)),
            ..App::default()
        };
        let mut term = Terminal::new(TestBackend::new(100, 24)).unwrap();
        term.draw(|f| {
            motion::Screen::default().render(f, &mut app, "lead");
        })
        .unwrap();
        let cells = term.backend().buffer().content();
        let mut swatches = cells.iter().filter(|c| c.symbol() == "█").peekable();
        assert!(swatches.peek().is_some());
        assert!(swatches.all(|c| !c.modifier.contains(Modifier::REVERSED)));
    }

    #[tokio::test]
    async fn palette_filters_commands_and_keeps_launch_review_local() {
        use KeyCode::*;
        let dir = tempfile::tempdir().unwrap();
        let client = Client {
            home: dir.path(),
            actor: "lead".into(),
            auto_start: false,
        };
        let mut app = App::default();
        app.replace(vec![json!({"task_id":3,"project":"demo","worker":"a","title":"Title","state":"assigned","lead":"lead"})]);
        let key = |c| KeyEvent::new(c, KeyModifiers::NONE);
        app.input(&client, KeyEvent::new(Char('p'), KeyModifiers::CONTROL))
            .await
            .unwrap();
        assert!(screen(&mut app, 42, 13).contains("Command palette"));
        assert!(screen(&mut app, 120, 35).contains("/dispatch"));
        app.palette.as_mut().unwrap().paste("not-a-command");
        app.input(&client, key(Enter)).await.unwrap();
        assert!(screen(&mut app, 42, 13).contains("No matching commands"));
        app.input(&client, key(Esc)).await.unwrap();
        for c in ":/dispatch".chars() {
            app.input(&client, key(Char(c))).await.unwrap();
        }
        app.input(&client, key(Enter)).await.unwrap();
        assert!(screen(&mut app, 110, 27).contains("Dispatch task #3"));
        app.input(&client, key(Esc)).await.unwrap();
        assert_eq!(app.key(), Some(3));
        assert!(!dir.path().join("jobctl.db").exists());
        app.live = Some(live::Monitor::default());
        let mut palette = Palette::default();
        palette.paste("/back");
        assert_eq!(palette.input(&app, "lead", key(Enter)), Some(Char('f')));
    }

    #[tokio::test]
    async fn layout_roundtrips_and_project_cursor_tracks_refresh() {
        use KeyCode::*;
        let dir = tempfile::tempdir().unwrap();
        let client = Client {
            home: dir.path(),
            actor: "lead".into(),
            auto_start: false,
        };
        let mut app = App::default();
        let group = |p: &str| {
            serde_json::from_value(
                json!({"project":p,"worker":"sam","open":2,"running":1,"blocked":1,"submitted":0}),
            )
            .unwrap()
        };
        app.workspace.update(vec![group("beta")]);
        app.replace(vec![json!({"task_id":7,"title":"Keep this title"})]);
        app.event = json!({"task_id":7,"body":"A long report"});
        assert!(!screen(&mut app, 122, 18).contains("All projects"));
        app.input(&client, KeyEvent::new(Char('s'), KeyModifiers::CONTROL))
            .await
            .unwrap();
        assert!(screen(&mut app, 122, 18).contains("All projects"));
        assert!(!screen(&mut app, 121, 18).contains("All projects"));
        app.workspace.open();
        assert!(screen(&mut app, 42, 13).contains("All projects"));
        app.workspace.input(Down);
        app.workspace.input(Down);
        app.workspace.update(vec![group("alpha"), group("beta")]);
        assert!(app.workspace.input(Enter));
        assert_eq!(app.workspace.scope.project.as_deref(), Some("beta"));
        assert_eq!(app.workspace.scope.worker.as_deref(), Some("sam"));
        app.input(&client, KeyEvent::new(Char('s'), KeyModifiers::CONTROL))
            .await
            .unwrap();
        app.input(&client, KeyEvent::new(Char('z'), KeyModifiers::NONE))
            .await
            .unwrap();
        let focused = screen(&mut app, 132, 24);
        assert!(focused.contains("Focus") && focused.contains("A long report"));
        assert!(!focused.contains("All projects") && !focused.contains("Tasks  1"));
        let saved = Workspace::load(dir.path());
        assert!(saved.prefs.focus && saved.prefs.collapsed);
        assert_eq!(saved.scope, Scope::default());
        app.input(&client, KeyEvent::new(Esc, KeyModifiers::NONE))
            .await
            .unwrap();
        assert!(!Workspace::load(dir.path()).prefs.focus);
        assert_eq!(app.key(), Some(7));
        app.switch(2);
        assert_eq!(app.workspace.scope.project.as_deref(), Some("beta"));
        assert!(app.workspace.prefs.collapsed);
        std::fs::write(dir.path().join("layout.json"), "{").unwrap();
        assert!(Workspace::load(dir.path()).prefs.collapsed);
    }
    #[tokio::test]
    async fn vim_keys_navigate_without_dispatching_or_editing_text() {
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let mut app = App {
            tab: 2,
            preview_height: 10,
            ..App::default()
        };
        app.replace((1..=5).map(|task| json!({"task_id":task})).collect());
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        for (c, id) in [('j', 2), ('G', 5), ('k', 4), ('g', 4), ('g', 1)] {
            app.input(&client, key(c)).await.unwrap();
            assert_eq!(app.key(), Some(id));
        }
        app.tab = 0;
        for (c, scroll) in [('d', 5), ('f', 15), ('u', 10), ('b', 0)] {
            app.input(
                &client,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
            )
            .await
            .unwrap();
            assert_eq!(app.scroll, scroll);
            assert!(app.launcher.is_none() && app.live.is_none());
        }
        assert_eq!(app.navigation(key('h')), Some(KeyCode::Left));
        assert_eq!(app.navigation(key('l')), Some(KeyCode::Right));
        for (c, code) in [('t', KeyCode::Tab), ('T', KeyCode::BackTab)] {
            assert_eq!(app.navigation(key('g')), None);
            assert_eq!(app.navigation(key(c)), Some(code));
        }
        for c in "nhjklggGt".chars() {
            app.input(&client, key(c)).await.unwrap();
        }
        assert!(screen(&mut app, 100, 30).contains("hjklggGt"));
    }

    #[tokio::test]
    async fn board_launch_reviews_without_sending_and_preserves_drafts() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        // No daemon is running. Opening, reviewing or cancelling must stay local.
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut app = App {
            theme: terminal_theme(),
            ..App::default()
        };
        app.input(&client, key(Char('n'))).await.unwrap();
        for (w, h) in [(132, 38), (42, 13)] {
            let text = screen(&mut app, w, h);
            assert!(text.contains("New worktree task") && text.contains("Enter review"));
            assert!(text.contains("Spec file") && text.contains("opencode"));
        }
        app.input(&client, key(Enter)).await.unwrap();
        assert!(screen(&mut app, 80, 24).contains("Enter a task title"));
        app.launcher.as_mut().unwrap().paste("Audit é");
        for code in [Backspace, Char('π'), Tab] {
            app.input(&client, key(code)).await.unwrap();
        }
        // A published crate has no Git checkout to review.
        let repo = tempfile::tempdir().unwrap();
        crate::worker::git(repo.path(), &["init"]).await.unwrap();
        crate::worker::git(
            repo.path(),
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "base",
            ],
        )
        .await
        .unwrap();
        app.launcher
            .as_mut()
            .unwrap()
            .paste(repo.path().to_str().unwrap());
        for code in [Tab, Right, Right, Enter, Enter] {
            app.input(&client, key(code)).await.unwrap();
        }
        let review = screen(&mut app, 100, 28);
        assert!(review.contains("Review launch") && review.contains("codex-worker"));
        assert!(review.contains("Audit π") && review.contains("CLI default"));
        let compact = screen(&mut app, 42, 13);
        assert!(compact.contains("model credits") && compact.contains("y launch"));
        app.input(&client, key(Esc)).await.unwrap();
        assert!(screen(&mut app, 80, 24).contains("Audit π"));
        app.input(&client, key(Esc)).await.unwrap();
        assert!(app.launcher.is_none());
    }

    #[tokio::test]
    async fn dispatch_only_targets_an_owned_assignment_and_survives_refresh() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let mut app = App::default();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        for (state, lead) in [("submitted", "lead"), ("assigned", "other")] {
            app.replace(vec![json!({"task_id":1,"state":state,"lead":lead})]);
            app.input(&client, key(Char('d'))).await.unwrap();
            assert!(app.launcher.is_none() && app.notice.is_some());
        }
        app.replace(vec![
            json!({"task_id":2,"title":"Pinned","state":"assigned",
                            "lead":"lead","worker":"worker-a","project":"demo"}),
        ]);
        app.input(&client, key(Char('d'))).await.unwrap();
        app.replace(vec![json!({"task_id":3,"title":"Another task"})]);
        let text = screen(&mut app, 80, 24);
        assert!(text.contains("Dispatch task #2") && text.contains("Pinned"));
        assert!(!text.contains("Spec file"));
        app.input(&client, key(Esc)).await.unwrap();
        assert_eq!(app.key(), Some(3));
    }

    #[tokio::test]
    async fn dashboard_response_keeps_separate_drafts_and_pins_the_event() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut app = App {
            theme: terminal_theme(),
            ..App::default()
        };
        app.replace(vec![
            json!({"task_id":4,"title":"Fix cache","state":"submitted"}),
        ]);
        app.history = vec![json!({"event_id":7}), json!({"event_id":9})];
        app.event = json!({"event_id":7,"task_id":4,"recipient":"lead","sender":"worker","kind":"submitted","body":"Verified"});
        assert!(app.response_hint("lead").is_none());
        app.event["event_id"] = json!(9);
        assert!(app.response_hint("other").is_none());
        assert!(screen(&mut app, 100, 24).contains("Enter review"));
        app.input(&client, key(Enter)).await.unwrap();
        app.input(&client, key(Enter)).await.unwrap();
        assert!(screen(&mut app, 42, 13).contains("Enter a message first"));
        app.response.as_mut().unwrap().paste(
            "Add coverage
for π",
        );
        app.input(&client, key(Tab)).await.unwrap();
        app.response.as_mut().unwrap().paste("Verified locally");
        app.select(0);
        app.input(&client, key(Enter)).await.unwrap();
        let text = screen(&mut app, 42, 13);
        assert!(text.contains("Task #4   E9") && text.contains("y approve"));
        assert!(text.contains("Verified locally") && !text.contains("Add coverage"));
        for code in [Esc, Tab, Enter] {
            app.input(&client, key(code)).await.unwrap();
        }
        let text = screen(&mut app, 110, 24);
        assert!(text.contains("y request changes") && text.contains("for π"));
        assert!(!text.contains("Verified locally"));
        for code in [Esc, Esc] {
            app.input(&client, key(code)).await.unwrap();
        }
        assert!(app.response.is_none());
    }

    #[tokio::test]
    async fn inbox_answers_distinguish_manual_recovery_and_keep_failed_drafts() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut app = App {
            tab: 1,
            ..App::default()
        };
        app.replace(vec![json!({"event_id":8,"task_id":2,"kind":"failed"})]);
        app.event =
            json!({"event_id":8,"task_id":2,"kind":"failed","recipient":"lead","sender":"other"});
        assert!(screen(&mut app, 42, 13).contains("Enter answer"));
        app.input(&client, key(Enter)).await.unwrap();
        assert!(screen(&mut app, 42, 13).contains("No worker restart"));
        for code in [Char('q'), Enter, Char('y')] {
            app.input(&client, key(code)).await.unwrap();
        }
        let text = screen(&mut app, 90, 20);
        assert!(text.contains("daemon unavailable") && text.contains("q▏"));
        app.input(&client, key(Esc)).await.unwrap();
        assert!(app.response.is_none());
    }

    #[test]
    fn refresh_keeps_selection_by_id_and_clears_stale_previews() {
        let mut app = App::default();
        let first = json!({"task_id":1,"title":"Cache"});
        let second = json!({"task_id":2,"title":"Storage"});
        app.replace(vec![first.clone()]);
        app.event = json!({"event_id":7,"body":"previous"});
        app.replace(vec![second.clone(), first.clone()]);
        assert_eq!(app.key(), Some(1));
        assert_eq!(app.event["event_id"], 7);
        app.filter = "STOR".into();
        app.replace(vec![second, first]);
        assert_eq!(app.key(), Some(2));
        assert!(app.event.is_null());
        app.switch(1);
        app.replace(vec![
            json!({"event_id":7,"task_id":1}),
            json!({"event_id":8,"task_id":1}),
        ]);
        app.select(1);
        assert_eq!(app.key(), Some(8));
    }

    #[tokio::test]
    async fn preview_can_cancel_or_save_without_changing_task_selection() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let mut app = App::default();
        app.replace(vec![json!({"task_id":9,"title":"Test themes"})]);
        app.event = json!({"event_id":11,"task_id":9,"body":"Test"});
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let initial = app.theme;
        for code in [Char('t'), Down] {
            app.input(&client, key(code)).await.unwrap();
        }
        let preview = app.picker.as_ref().unwrap().preview().unwrap();
        assert_ne!(initial, preview);
        let mut terminal = Terminal::new(TestBackend::new(100, 22)).unwrap();
        terminal
            .draw(|f| {
                motion::Screen::default().render(f, &mut app, "lead");
            })
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(0, 1)].bg, preview.bg);
        app.input(&client, key(Esc)).await.unwrap();
        assert!(app.picker.is_none());
        assert_eq!(app.theme, initial);
        assert!(!home.path().join("theme").exists());
        for code in [Char('t'), Char('z'), Char('z'), Enter] {
            app.input(&client, key(code)).await.unwrap();
        }
        assert!(screen(&mut app, 42, 13).contains("No matching themes"));
        for code in [Backspace, Backspace, Char('n'), Char('o'), Char('r'), Enter] {
            app.input(&client, key(code)).await.unwrap();
        }
        assert!(app.picker.is_none());
        assert_eq!(app.key(), Some(9));
        assert_eq!(app.event["event_id"], 11);
        assert_eq!(Theme::load(home.path()).name, "Nord");
        app.switch(1);
        assert_eq!(app.theme.name, "Nord");
    }

    #[test]
    fn unchanged_report_reuses_visible_cells_until_event_or_layout_changes() {
        let mut app = App::default();
        app.replace(vec![
            json!({"task_id":1,"title":"Review","state":"submitted"}),
        ]);
        app.event = json!({"event_id":1,"body":"**Original**"});
        let first = screen(&mut app, 108, 22);
        let before = app.report.as_ref().unwrap().cells.content.as_ptr();
        assert_eq!(screen(&mut app, 108, 22), first);
        assert_eq!(app.report.as_ref().unwrap().cells.content.as_ptr(), before);
        app.event = json!({"event_id":2,"body":"**Revised**"});
        assert!(screen(&mut app, 108, 22).contains("Revised"));
        app.theme = terminal_theme();
        assert!(screen(&mut app, 72, 24).contains("Revised"));
        assert_eq!(app.report.unwrap().theme, terminal_theme());
    }

    #[test]
    fn preview_renders_markdown_in_both_layouts() {
        let mut app = App::default();
        app.replace(vec![
            json!({"task_id":1,"title":"Audit","state":"submitted"}),
        ]);
        app.event = json!({"event_id":5,"task_id":1,"body":"**Verified**\n\n\u{001b}[31m"});
        for (w, h) in [(108, 22), (72, 24)] {
            let text = screen(&mut app, w, h);
            assert!(text.contains("Audit") && text.contains("Verified"));
            assert!(!text.contains("**") && !text.contains('\u{001b}'));
        }
        assert!(screen(&mut app, 38, 11).contains("Resize"));
    }
    fn frame(app: &mut App, screen: &mut motion::Screen, w: u16, h: u16) -> Buffer {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| screen.render(f, app, "lead")).unwrap();
        term.backend().buffer().clone()
    }

    #[tokio::test]
    async fn motion_is_local_and_pause_survives_tab_changes() {
        let home = tempfile::tempdir().unwrap();
        let client = Client {
            auto_start: false,
            home: home.path(),
            actor: "lead".into(),
        };
        let mut app = App::default();
        let mut screen = motion::Screen::default();
        let initial = frame(&mut app, &mut screen, 100, 30);
        screen.advance(Duration::from_millis(500));
        let moving = frame(&mut app, &mut screen, 100, 30);
        assert_ne!(initial, moving);
        let key = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE);
        app.input(&client, key).await.unwrap();
        screen.invalidate();
        let paused = frame(&mut app, &mut screen, 100, 30);
        assert!(app.paused && screen.interval().is_none());
        assert_eq!(moving, paused);
        screen.advance(Duration::from_secs(3));
        assert_eq!(paused, frame(&mut app, &mut screen, 100, 30));
        app.switch(1);
        assert!(app.paused);
        app.input(&client, key).await.unwrap();
        frame(&mut app, &mut screen, 100, 30);
        assert!(screen.interval().is_some());
    }

    #[test]
    fn live_frames_keep_reports_still_and_follow_visible_workers() {
        let mut app = App::default();
        let mut screen = motion::Screen::default();
        app.replace(
            (1..=10)
                .map(|id| json!({"task_id":id,"state":"running","title":"Trace"}))
                .collect(),
        );
        app.select(9);
        app.event = json!({"task_id":10,"event_id":11,"body":"**Review**"});
        let before = frame(&mut app, &mut screen, 110, 24);
        assert!(app.list.offset() > 0);
        screen.advance(Duration::from_millis(300));
        let after = frame(&mut app, &mut screen, 110, 24);
        for y in 5..24 {
            for x in 0..110 {
                if x == 4 && (7..22).contains(&y) && (y - 7) % 3 == 0 {
                    assert_ne!(before[(x, y)].symbol(), after[(x, y)].symbol());
                } else {
                    assert_eq!(before[(x, y)], after[(x, y)]);
                }
            }
        }
        let small = frame(&mut app, &mut screen, 42, 13);
        assert_eq!(small.area.width, 42);
        assert_eq!(app.key(), Some(10));
        app.rows[9]["state"] = json!("submitted");
        screen.invalidate();
        let refreshed = frame(&mut app, &mut screen, 42, 13);
        assert_eq!(refreshed[(4, 4)].symbol(), "◆");
        app.notice = Some("Review sent".into());
        screen.invalidate();
        frame(&mut app, &mut screen, 42, 13);
        assert!(screen.interval().is_none());
        app.notice = None;
        app.launcher = Some(Launcher::default());
        screen.invalidate();
        frame(&mut app, &mut screen, 42, 13);
        assert!(screen.interval().is_none());
    }

    #[test]
    fn timeline_tracks_selection_in_long_histories() {
        let mut app = App {
            history: (0..100)
                .map(|id| json!({"event_id":id,"kind":"answer"}))
                .collect(),
            ..App::default()
        };
        for id in [0, 50, 99] {
            app.event = app.history[id].clone();
            let line = app.timeline(42, app.theme).unwrap();
            assert!(line.width() < 42);
            let text = line.to_string();
            assert_eq!(text.matches("◆").count(), 1);
            assert_eq!(text.starts_with(" ←"), id == 0);
            assert_eq!(text.ends_with("→ "), id == 99);
        }
    }

    #[test]
    fn empty_actions_fit_each_theme_and_compact_layout() {
        let mut app = App::default();
        for theme in crate::theme::THEMES {
            app.theme = *theme;
            for (tab, action) in [
                "New worktree task",
                "Return to Board",
                "Dispatch from Board",
            ]
            .iter()
            .enumerate()
            {
                app.switch(tab);
                for (w, h) in [(42, 13), (78, 19), (80, 24), (132, 40)] {
                    let preview = screen(&mut app, w, h);
                    assert!(preview.contains(action) && preview.contains("q quit"));
                    assert!(
                        preview
                            .chars()
                            .any(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
                    );
                }
            }
        }
    }
}
