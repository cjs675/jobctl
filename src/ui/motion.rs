//! A projected ribbon sampled on the 2 × 4 dot grid of each Braille cell.
use super::{App, Theme};
use ratatui::prelude::*;
use std::time::Duration;

/// Keep the expensive parts of a frame (Markdown, layout, lists) off the animation clock.
/// Input, resize and daemon refresh all discard this snapshot before the next frame.
#[derive(Default)]
pub(super) struct Screen {
    snapshot: Option<(Buffer, Animation)>,
    phase: f32,
}

impl Screen {
    pub(super) fn invalidate(&mut self) {
        self.snapshot = None;
    }

    pub(super) fn interval(&self) -> Option<Duration> {
        let (_, animation) = self.snapshot.as_ref()?;
        Some(Duration::from_millis(if animation.active() {
            66
        } else {
            100
        }))
    }

    pub(super) fn advance(&mut self, elapsed: Duration) {
        if let Some((_, animation)) = &self.snapshot {
            let speed = if animation.active() { 1.1 } else { 0.52 };
            self.phase =
                (self.phase + elapsed.as_secs_f32() * speed) % (std::f32::consts::TAU * 10.0);
        }
    }

    pub(super) fn render(&mut self, frame: &mut Frame, app: &mut App, actor: &str) {
        if let Some((base, _)) = &self.snapshot
            && base.area == frame.area()
        {
            frame.buffer_mut().content.clone_from_slice(&base.content);
        } else {
            self.snapshot = app
                .draw(frame, actor, self.phase)
                .map(|animation| (frame.buffer_mut().clone(), animation));
        }
        if let Some((_, animation)) = &self.snapshot {
            animation.paint(frame.buffer_mut(), self.phase);
        }
    }
}

pub(super) enum Animation {
    Ribbon(Ribbon),
    Graph(super::live::Graph),
}

impl Animation {
    fn active(&self) -> bool {
        match self {
            Self::Ribbon(r) => r.active,
            Self::Graph(g) => g.active(),
        }
    }

    fn paint(&self, buf: &mut Buffer, phase: f32) {
        match self {
            Self::Ribbon(r) => r.paint(buf, phase),
            Self::Graph(g) => g.paint(buf, phase),
        }
    }
}

pub(super) struct Ribbon {
    pub area: Rect,
    pub theme: Theme,
    pub active: bool,
    pub signal: Option<Color>,
    pub workers: Vec<Position>,
}

pub(super) fn blend(a: Color, b: Color, k: f32) -> Color {
    if let (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) = (a, b) {
        let mix = |lo: u8, hi: u8| (lo as f32 + (hi as f32 - lo as f32) * k) as u8;
        Color::Rgb(mix(r, x), mix(g, y), mix(b, z))
    } else if k < 0.5 {
        a
    } else {
        b
    }
}

// The left and right halves of a Unicode Braille cell have nonconsecutive dot numbers.
pub(super) const DOTS: [[u8; 4]; 2] = [[1, 2, 4, 64], [8, 16, 32, 128]];

#[derive(Clone, Copy, Default)]
struct Sample {
    dots: u8,
    light: f32,
}

impl Ribbon {
    pub(super) fn paint(&self, buf: &mut Buffer, t: f32) {
        let Self { area, theme, .. } = self;
        const SPINNER: [char; 8] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠇'];
        for pos in &self.workers {
            buf[*pos].set_char(SPINNER[(t * 8.0) as usize % SPINNER.len()]);
        }
        let height = area.height as usize;
        let strands = (height + usize::from(self.active)).clamp(3, 11);
        let mut column = vec![Sample::default(); height];
        let mid = (height * 4 - 1) as f32 * 0.5;
        for x in 0..area.width {
            column.fill(Sample::default());
            for (sub, dots) in DOTS.iter().enumerate() {
                let u = (2.0 * x as f32 + sub as f32) / (2.0 * area.width as f32 - 1.0);
                let phase = 8.0 * u - t;
                let center = 0.43 * phase.sin() + 0.14 * (13.0 * u + t * 0.7).cos();
                // Twist the cross section about the centerline. Near strands catch the light.
                let (twist, depth) = (9.8 * u + t * 0.6).sin_cos();
                for i in 0..strands {
                    let s = 2.0 * i as f32 / (strands - 1) as f32 - 1.0;
                    let bend = (1.0 - s * s) * 0.36;
                    let z = s * depth - bend * twist;
                    let y = center + 0.42 * (s * twist + bend * depth) / (1.12 - z * 0.12);
                    let dot = (((1.0 + y) * mid).round() as usize).min(height * 4 - 1);
                    let sample = &mut column[dot / 4];
                    sample.dots |= dots[dot % 4];
                    sample.light = sample.light.max(0.53 + 0.40 * z + 0.07 * s.abs());
                }
            }
            let u = x as f32 / area.width as f32;
            let fade = (u.min(1.0 - u) * 7.0).min(1.0);
            let hue = blend(
                theme.info,
                theme.accent,
                ((1.0 + (u * 6.0 - t).cos()) * 5.0).round() / 10.0,
            );
            let pulse = (u * 9.0 - t * 2.4).cos().max(0.0).powi(8);
            let hue = self.signal.map_or(hue, |accent| {
                let front = (u * 6.0 + t * 2.0).cos().max(0.0).powi(3);
                blend(hue, accent, 0.25 + 0.75 * front)
            });
            for (y, sample) in column.iter().enumerate() {
                if sample.dots == 0 {
                    continue;
                }
                let light = (sample.light + 0.35 * pulse).min(1.0) * fade;
                let color = blend(theme.border, hue, (light.sqrt() * 12.0).round() / 12.0);
                let glyph = char::from_u32(0x2800 + sample.dots as u32).unwrap();
                buf[(area.x + x, area.y + y as u16)]
                    .set_char(glyph)
                    .set_fg(color);
            }
        }
    }
}

// Two vertical pixels per terminal cell.
const LOGO: [&str; 4] = [
    "  ▀        █          ▄    █ ",
    "  █  ▄▀▀▄  █▀▀▄  ▄▀▀  █▀▀  █ ",
    "  █  ▀▄▄▀  █▄▄▀  ▀▄▄  ▀▄▄  █ ",
    "▀▀▀                          ",
];

pub(super) fn logo(frame: &mut Frame, area: Rect, theme: Theme) {
    for (i, row) in LOGO.iter().enumerate() {
        let color = blend(theme.accent, theme.muted, i as f32 / 3.0);
        frame.render_widget(
            Line::from(*row).fg(color).centered(),
            Rect::new(area.x, area.y + i as u16, area.width, 1),
        );
    }
}
