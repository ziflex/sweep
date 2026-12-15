//! Semantic styles for the explorer. Terminal and Mono inherit the user's
//! surface. RGB themes own both sides of every colour pair.
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Color::Rgb, Modifier, Style},
    text::{Line, Span},
    widgets::Clear,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Terminal,
    Mono,
    Midnight,
    Paper,
}

struct Palette {
    canvas: Color,
    primary: Color,
    secondary: Color,
    accent: Color,
    focus: Color,
    focused_text: Color,
    mark: Color,
    warning: Color,
    error: Color,
}

const MIDNIGHT: Palette = Palette {
    canvas: Rgb(11, 9, 40),
    primary: Rgb(243, 242, 252),
    secondary: Rgb(172, 175, 201),
    accent: Rgb(135, 252, 178),
    focus: Rgb(1, 88, 79),
    focused_text: Rgb(245, 255, 249),
    mark: Rgb(253, 212, 24),
    warning: Rgb(255, 170, 8),
    error: Rgb(255, 151, 143),
};
const PAPER: Palette = Palette {
    canvas: Rgb(255, 249, 239),
    primary: Rgb(20, 45, 48),
    secondary: Rgb(86, 97, 109),
    accent: Rgb(0, 107, 86),
    focus: Rgb(0, 61, 58),
    focused_text: Rgb(219, 255, 225),
    mark: Rgb(162, 78, 0),
    warning: Rgb(132, 47, 10),
    error: Rgb(179, 27, 52),
};

impl Theme {
    fn palette(self) -> Option<&'static Palette> {
        match self {
            Self::Midnight => Some(&MIDNIGHT),
            Self::Paper => Some(&PAPER),
            Self::Terminal | Self::Mono => None,
        }
    }

    pub(super) fn retro(self) -> bool {
        self.palette().is_some()
    }

    pub(super) fn paint(self, f: &mut Frame<'_>, area: Rect) {
        if let Some(p) = self.palette() {
            f.buffer_mut()
                .set_style(area, self.plain().fg(p.primary).bg(p.canvas));
        }
    }

    pub(super) fn clear(self, f: &mut Frame<'_>, area: Rect) {
        f.render_widget(Clear, area);
        self.paint(f, area);
    }

    pub fn plain(self) -> Style {
        Style::new()
    }
    pub fn bold(self) -> Style {
        self.plain().add_modifier(Modifier::BOLD)
    }
    pub fn dim(self) -> Style {
        match self.palette() {
            Some(p) => self.plain().fg(p.secondary),
            None => self.plain().add_modifier(Modifier::DIM),
        }
    }
    pub fn cursor(self) -> Style {
        match self.palette() {
            Some(p) => self.plain().fg(p.focused_text).bg(p.focus),
            None => self.plain().add_modifier(Modifier::REVERSED),
        }
    }
    pub(super) fn badge(self) -> Style {
        match self.palette() {
            Some(p) => self.bold().fg(p.canvas).bg(p.accent),
            None => self.cursor(),
        }
    }
    pub(super) fn accent(self) -> Style {
        self.palette()
            .map_or(self.bold(), |p| self.bold().fg(p.accent))
    }
    pub fn warn(self) -> Style {
        match self.palette() {
            Some(p) => self.plain().fg(p.warning),
            None if self == Self::Terminal => self.plain().fg(Color::Yellow),
            None => self.bold(),
        }
    }
    pub fn error(self) -> Style {
        match self.palette() {
            Some(p) => self.plain().fg(p.error),
            None if self == Self::Terminal => self.plain().fg(Color::Red),
            None => self.bold(),
        }
    }
    pub fn mark(self) -> Style {
        match self.palette() {
            Some(p) => self.bold().fg(p.mark),
            None if self == Self::Terminal => self.bold().fg(Color::Cyan),
            None => self.bold(),
        }
    }
    pub fn bar(self) -> Style {
        match self.palette() {
            Some(p) => self.plain().fg(p.accent),
            None if self == Self::Terminal => self.plain().fg(Color::Blue),
            None => self.plain(),
        }
    }

    // Explicit span colours override the line style in Ratatui. Resolve the
    // secondary text and indicators against the band before building spans.
    pub(super) fn row(self, focused: bool) -> Row {
        let band = focused && self.retro();
        Row {
            base: if focused { self.cursor() } else { self.plain() },
            fill: band,
            secondary: if band { self.plain() } else { self.dim() },
            mark: if band {
                self.bold().fg(MIDNIGHT.mark)
            } else {
                self.mark()
            },
            warning: if band {
                self.plain().fg(Rgb(255, 206, 137))
            } else {
                self.warn()
            },
            error: if band {
                self.bold().fg(Rgb(255, 188, 190))
            } else {
                self.error()
            },
            bar: if band {
                self.plain().fg(MIDNIGHT.accent)
            } else {
                self.bar()
            },
        }
    }
}

pub(super) struct Row {
    base: Style,
    fill: bool,
    pub secondary: Style,
    pub mark: Style,
    pub warning: Style,
    pub error: Style,
    pub bar: Style,
}

impl Row {
    pub fn finish(&self, mut line: Line<'static>, width: usize) -> Line<'static> {
        // Paragraph only paints glyph cells, including on short rows.
        if self.fill && line.width() < width {
            line.push_span(Span::raw(" ".repeat(width - line.width())));
        }
        line.style(self.base)
    }
}
