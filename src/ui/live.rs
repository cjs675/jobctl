//! Fullscreen activity monitor. The daemon supplies all labels and transitions.
//! Animation frames only project the current snapshot, never issue worker calls.
use super::{
    Client, Command, Theme, field,
    motion::{DOTS, blend},
};
use anyhow::Result;
use crossterm::event::KeyCode;
use ratatui::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::{
    f32::consts::{PI, TAU},
    time::Instant,
};

#[derive(Default, Deserialize)]
struct Snapshot {
    tasks: Vec<Value>,
    events: Vec<Value>,
}

#[derive(Default)]
pub(super) struct Monitor {
    data: Snapshot,
    offset: usize,
    event_offset: usize,
    page: usize,
    // First load is history. Only events seen after that are animated as deliveries.
    previous: Option<(i64, i64)>,
    received: Option<Instant>,
}

impl Monitor {
    pub(super) async fn refresh(&mut self, client: &Client<'_>) -> Result<()> {
        let data = serde_json::from_value(client.call(Command::Live).await?)?;
        self.update(data);
        Ok(())
    }

    fn update(&mut self, data: Snapshot) {
        if self.received.is_some() {
            let latest = |key: &str| {
                self.data
                    .events
                    .iter()
                    .find_map(|e| e[key].as_i64())
                    .unwrap_or_default()
            };
            self.previous = Some((latest("event_id"), latest("call_id")));
        }
        self.received = Some(Instant::now());
        self.data = data;
    }

    pub(super) fn navigate(&mut self, key: KeyCode) {
        use KeyCode::*;
        match key {
            Down => self.offset += 1,
            Up => self.offset = self.offset.saturating_sub(1),
            Right | PageDown => self.event_offset += self.page,
            Left | PageUp => self.event_offset = self.event_offset.saturating_sub(self.page),
            Char('G') | End => {
                self.offset = self.data.tasks.len();
                self.event_offset = self.data.events.len();
            }
            Char('g') | Home => {
                self.offset = 0;
                self.event_offset = 0;
            }
            _ => (),
        }
    }

    pub(super) fn draw(&mut self, f: &mut Frame, theme: Theme, paused: bool) -> Graph {
        let area = f.area();
        let wide = area.width >= 78;
        let feed = (area.height / 4).clamp(3, 12);
        let [top, counts, map, divider, events, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(feed),
            Constraint::Length(1),
        ])
        .areas(area);
        let tasks = &self.data.tasks;
        let log = &self.data.events;
        let count = |state: &str| tasks.iter().filter(|r| r["state"] == state).count();
        let active = count("running");
        let capacity = (map.height / 3).max(1) as usize;
        self.offset = self.offset.min(tasks.len().saturating_sub(capacity));
        let visible = &tasks[self.offset..tasks.len().min(self.offset + capacity)];
        let range = if tasks.len() > visible.len() {
            format!(
                "  {}–{} of {}",
                self.offset + 1,
                self.offset + visible.len(),
                tasks.len()
            )
        } else {
            String::new()
        };
        f.render_widget(
            Line::from(vec![
                Span::styled(" jobctl ", theme.badge()),
                "  LIVE ".fg(theme.accent).bold(),
                " /  All projects".fg(theme.muted),
                range.fg(theme.info),
            ]),
            top,
        );
        let status = if paused {
            "motion paused"
        } else {
            "live updates"
        };
        if wide {
            f.render_widget(
                Line::from(format!("{status}  ").fg(theme.muted)).right_aligned(),
                top,
            );
        }
        f.render_widget(
            Line::from(vec![
                format!(" {} open  ", tasks.len()).bold(),
                format!("{} running  ", active).fg(theme.accent),
                format!("{} blocked  ", count("blocked")).fg(theme.warning),
                format!("{} review", count("submitted")).fg(theme.ok),
            ]),
            counts,
        );

        let width = if wide {
            ((u32::from(area.width) * 54 / 100) as u16).min(area.width - 38)
        } else {
            area.width / 3
        };
        let field_area = Rect::new(map.x, map.y, width, map.height);
        let mut lanes = Vec::new();
        let label_x = field_area.right() + 2;
        let label_width = area.right() - label_x - 1;
        if tasks.is_empty() {
            let y = map.y + map.height / 2;
            f.render_widget(
                Line::from("No open tasks").bold(),
                Rect::new(label_x, y - 1, label_width, 1),
            );
            f.render_widget(
                Line::from("Waiting for assignments").fg(theme.muted),
                Rect::new(label_x, y + 1, label_width, 1),
            );
        }
        for (i, task) in visible.iter().enumerate() {
            let y = map.y + ((2 * i + 1) * map.height as usize / (2 * visible.len())) as u16;
            let state = field(task, "state");
            let phase = field(task, "phase");
            let working = state == "running";
            let stopped = matches!(phase.as_str(), "failed" | "cancelled");
            let label = if (stopped && state == "blocked")
                || (working && matches!(phase.as_str(), "queued" | "preparing" | "watching"))
            {
                &phase
            } else {
                &state
            };
            let color = theme.tint(label);
            let id = field(task, "task_id");
            let title = field(task, "title");
            let project = field(task, "project");
            let backend = field(task, "backend");
            let route = format!("{} → {}", field(task, "lead"), field(task, "worker"));
            let badge = if backend.is_empty() || (working && stopped) {
                String::new()
            } else {
                format!(" · {backend}")
            };
            let row = |dy| Rect::new(label_x, y - 1 + dy, label_width, 1);
            f.render_widget(
                Line::from(vec![
                    format!("#{id} ").fg(theme.muted),
                    format!("{label}  ").fg(color).bold(),
                    title.bold(),
                ]),
                row(0),
            );
            f.render_widget(
                Line::from(vec![
                    route.fg(theme.fg),
                    format!("{badge} · {project}").fg(theme.muted),
                ]),
                row(1),
            );

            let incoming = log
                .iter()
                .find(|e| e["task_id"] == task["task_id"] && self.fresh(e));
            let delivery = incoming
                .zip(self.received)
                .filter(|_| !paused)
                .map(|(e, start)| Delivery {
                    start,
                    returning: e["sender"] == task["worker"],
                    color: theme.tint(e["kind"].as_str().unwrap_or_default()),
                });
            lanes.push(Lane {
                y,
                color,
                working,
                blocked: state == "blocked",
                delivery,
            });
        }

        self.page = events.height as usize;
        self.event_offset = self.event_offset.min(log.len().saturating_sub(self.page));
        let heading = if self.event_offset == 0 {
            "Recent events".into()
        } else {
            format!("Recent events  +{}", self.event_offset)
        };
        f.render_widget(
            Line::from(vec![
                format!(" {heading}  ").fg(theme.fg).bold(),
                "─".repeat(area.width.into()).fg(theme.border),
            ]),
            divider,
        );
        if log.is_empty() {
            f.render_widget(Line::from(" No events yet").fg(theme.muted), events);
        }
        for (i, event) in log
            .iter()
            .skip(self.event_offset)
            .take(self.page)
            .enumerate()
        {
            let stamp = field(event, "created_at");
            let time = stamp.get(11..19).unwrap_or_default();
            let kind = field(event, "kind");
            let tint = theme.tint(&kind);
            let label = if kind == "call" {
                format!("call {}", field(event, "backend"))
            } else {
                kind
            };
            let route = format!("{} → {}", field(event, "sender"), field(event, "recipient"));
            let mut spans = vec![if self.fresh(event) {
                "◆ ".fg(tint)
            } else {
                "  ".into()
            }];
            if wide {
                spans.push(format!("{time}Z  ").fg(theme.muted));
            }
            spans.push(format!("{label:<13} ").fg(tint));
            spans.push(format!("#{}  ", field(event, "task_id")).bold());
            spans.push(route.into());
            spans.push(
                format!(
                    "  ·  {} / {}",
                    field(event, "project"),
                    field(event, "title")
                )
                .fg(theme.muted),
            );
            f.render_widget(
                Line::from(spans),
                Rect::new(events.x, events.y + i as u16, events.width, 1),
            );
        }
        let hint = if area.width >= 86 {
            "f/Esc back   ↑↓/jk tasks   hl events   gg latest   v motion   r refresh   q quit"
        } else {
            "f back  ↑↓ tasks  PgDn log  v motion  q"
        };
        f.render_widget(Line::from(hint).centered().fg(theme.muted), footer);
        Graph {
            area: field_area,
            theme,
            lanes,
        }
    }

    fn fresh(&self, event: &Value) -> bool {
        self.previous.is_some_and(|(last, call)| {
            event["event_id"].as_i64().is_some_and(|n| n > last)
                || event["call_id"].as_i64().is_some_and(|n| n > call)
        })
    }
}

struct Delivery {
    start: Instant,
    returning: bool,
    color: Color,
}
struct Lane {
    y: u16,
    color: Color,
    working: bool,
    blocked: bool,
    delivery: Option<Delivery>,
}

pub(super) struct Graph {
    area: Rect,
    theme: Theme,
    lanes: Vec<Lane>,
}

impl Graph {
    pub(super) fn active(&self) -> bool {
        self.lanes
            .iter()
            .any(|lane| lane.working || lane.delivery.is_some())
    }

    pub(super) fn paint(&self, buf: &mut Buffer, t: f32) {
        let area = self.area;
        let theme = self.theme;
        // Braille gives nearly square pixels on a typical 1:2 terminal grid.
        let width = area.width as f32 * 2.0;
        let height = area.height as f32 * 4.0;
        let cx = width * if self.lanes.is_empty() { 0.5 } else { 0.26 };
        let cy = height * 0.5;
        let radius = (cx * 0.84).min(height * 0.43);
        let mut plot = |x: f32, y: f32, color| {
            let x = x.round() as i32;
            let y = y.round() as i32;
            if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                return;
            }
            let cell = &mut buf[(area.x + x as u16 / 2, area.y + y as u16 / 4)];
            let bits = cell.symbol().chars().next().unwrap_or(' ') as u32;
            let bits = if (0x2800..=0x28ff).contains(&bits) {
                bits
            } else {
                0x2800
            };
            let dot = DOTS[x as usize % 2][y as usize % 4];
            cell.set_char(char::from_u32(bits | dot as u32).unwrap())
                .set_fg(color);
        };
        for (n, lane) in self.lanes.iter().enumerate() {
            let end = (lane.y - area.y) as f32 * 4.0 + 1.5;
            let span = width - cx - 3.0;
            let delivery = lane.delivery.as_ref().and_then(|event| {
                let time = event.start.elapsed().as_secs_f32() / 0.94;
                (time < 1.0)
                    .then_some((if event.returning { 1.0 - time } else { time }, event.color))
            });
            for step in 0..=span as usize {
                let u = step as f32 / span;
                let x = cx + step as f32;
                let bend = (u * PI).sin();
                let y = cy + (end - cy) * u * u * (3.0 - 2.0 * u);
                let wave = (u * 10.0 - t * 2.5 + n as f32).sin();
                let power = if lane.working {
                    0.55 + 0.42 * wave
                } else if lane.blocked {
                    0.72 + 0.27 * (t * 3.0).cos()
                } else {
                    0.55
                };
                let color = blend(theme.border, lane.color, power);
                let spread = if lane.working { bend * 2.4 * wave } else { 0.0 };
                plot(x, y + spread, color);
                if lane.working {
                    plot(x, y - spread, color);
                }
                if let Some((position, tint)) = delivery {
                    let distance = (position - u).abs() * span;
                    if distance < 4.0 {
                        let radius = (2.5 - distance * 0.6) as i32;
                        for dy in -radius..=radius {
                            plot(x, y + dy as f32, tint);
                        }
                    }
                }
            }
        }

        // A rotating wireframe sphere at the hub. Project the tilted meridians
        // onto the screen and dim the points on the far hemisphere.
        let (sin, cos) = (0.35 + 0.45 * (t * 0.6).sin()).sin_cos();
        for ring in 0..12 {
            let (a, b) = (ring as f32 * TAU / 12.0 + t * 0.7).sin_cos();
            let steps = (radius * PI).ceil() as usize;
            for j in 0..=steps {
                let (r, h) = (j as f32 * PI / steps as f32).sin_cos();
                let z = r * b;
                let x = r * a;
                let shade = blend(theme.info, theme.accent, (h + 1.0) * 0.5);
                let light = if z < 0.0 { 0.22 } else { 0.65 + 0.35 * z };
                plot(
                    cx + radius * (x * cos - h * sin),
                    cy + radius * (h * cos + x * sin),
                    blend(theme.border, shade, light),
                );
            }
        }
        // Draw a faint inclined orbit through the hub. A bright point marks its near side.
        if radius > 9.0 {
            let steps = (radius * TAU * 1.25) as usize;
            for i in 0..steps {
                let angle = TAU * i as f32 / steps as f32;
                let (z, x) = angle.sin_cos();
                let y = 0.29 * z;
                if z < 0.0 && x.abs() < 0.82 {
                    continue;
                }
                let power = (angle - t * 1.8).cos().max(0.0).powi(24);
                let ink = blend(theme.border, theme.accent, 0.27 + 0.73 * power);
                plot(
                    cx + radius * 1.17 * (x * cos + y * sin),
                    cy + radius * 1.17 * (y * cos - x * sin),
                    ink,
                );
            }
        }
        for lane in &self.lanes {
            buf[(area.right() - 1, lane.y)]
                .set_symbol(if lane.blocked { "◆" } else { "●" })
                .set_fg(lane.color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    fn snapshot(event: i64, kind: &str, sender: &str) -> Snapshot {
        Snapshot {
            tasks: vec![
                json!({"task_id":1,"lead":"head","worker":"pi-1","state":"running","title":"Test docs"}),
            ],
            events: vec![json!({"event_id":event,"kind":kind,"task_id":1,"sender":sender})],
        }
    }

    #[test]
    fn refresh_label_preserves_live_header_colors() {
        for &theme in crate::theme::THEMES {
            let mut term = Terminal::new(TestBackend::new(112, 27)).unwrap();
            term.draw(|f| {
                Monitor::default().draw(f, theme, false);
            })
            .unwrap();
            let buf = term.backend().buffer();
            assert_eq!(buf[(1, 0)].fg, theme.badge().fg.unwrap(), "{}", theme.name);
            assert_eq!(buf[(10, 0)].fg, theme.accent, "{}", theme.name);
            assert_eq!(buf[(102, 0)].fg, theme.muted, "{}", theme.name);
        }
    }

    #[test]
    fn animate_only_new_deliveries_in_sender_direction() {
        let mut monitor = Monitor::default();
        let graph = |monitor: &mut Monitor, paused| {
            let mut term = Terminal::new(TestBackend::new(100, 24)).unwrap();
            let mut graph = None;
            term.draw(|f| graph = Some(monitor.draw(f, Theme::default(), paused)))
                .unwrap();
            graph.unwrap()
        };
        monitor.update(snapshot(1, "assigned", "head"));
        assert!(graph(&mut monitor, false).lanes[0].delivery.is_none());
        monitor.update(snapshot(2, "question", "pi-1"));
        assert!(
            graph(&mut monitor, false).lanes[0]
                .delivery
                .as_ref()
                .unwrap()
                .returning
        );
        assert!(graph(&mut monitor, true).lanes[0].delivery.is_none());
        monitor.update(snapshot(3, "answer", "head"));
        assert!(
            !graph(&mut monitor, false).lanes[0]
                .delivery
                .as_ref()
                .unwrap()
                .returning
        );
        monitor.update(snapshot(3, "answer", "head"));
        assert!(graph(&mut monitor, false).lanes[0].delivery.is_none());
    }

    #[test]
    fn live_fits_compact_terminals_and_clamps_scroll_after_changes() {
        let mut monitor = Monitor::default();
        let mut data = snapshot(7, "submitted", "pi-1");
        data.tasks.resize(100, data.tasks[0].clone());
        data.events.resize(50, data.events[0].clone());
        monitor.update(data);
        for (w, h) in [(42, 13), (80, 24), (132, 40)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            for key in [KeyCode::Down, KeyCode::PageDown, KeyCode::Home] {
                monitor.navigate(key);
                term.draw(|f| {
                    let graph = monitor.draw(f, Theme::default(), false);
                    graph.paint(f.buffer_mut(), 1.0);
                })
                .unwrap();
            }
            assert_eq!((monitor.offset, monitor.event_offset), (0, 0));
        }
        monitor.navigate(KeyCode::Down);
        monitor.navigate(KeyCode::PageDown);
        monitor.update(Snapshot::default());
        let mut term = Terminal::new(TestBackend::new(42, 13)).unwrap();
        term.draw(|f| {
            monitor
                .draw(f, Theme::default(), false)
                .paint(f.buffer_mut(), 0.0);
        })
        .unwrap();
        assert_eq!((monitor.offset, monitor.event_offset), (0, 0));
    }
}
