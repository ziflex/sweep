//! Only fixed UI labels are shortcuts. Fit complete groups before styling
//! them, so a theme or a literal path cannot change which keys are shown.
use super::{Line, Rect, Span, Theme, text};

pub(super) struct Layout {
    pub content: Rect,
    pub status: Rect,
    pub keys: Rect,
}

pub(super) fn layout(area: Rect) -> Layout {
    let content = Rect {
        height: area.height.saturating_sub(2),
        ..area
    };
    Layout {
        content,
        status: Rect::new(area.x, content.bottom(), area.width, 1),
        keys: Rect::new(area.x, content.bottom() + 1, area.width, 1),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    Secondary,
    Normal,
    Essential,
}

#[derive(Clone, Copy)]
pub(super) struct Hint {
    full: &'static str,
    short: &'static str,
    priority: Priority,
    danger: bool,
}

pub(super) fn hint(label: &'static str) -> Hint {
    Hint {
        full: label,
        short: label,
        priority: Priority::Normal,
        danger: false,
    }
}

impl Hint {
    pub fn compact(self, short: &'static str) -> Self {
        Self { short, ..self }
    }
    pub fn essential(self) -> Self {
        Self {
            priority: Priority::Essential,
            ..self
        }
    }
    pub fn secondary(self) -> Self {
        Self {
            priority: Priority::Secondary,
            ..self
        }
    }
    pub fn danger(self, danger: bool) -> Self {
        Self { danger, ..self }
    }
}

pub(super) fn scroll() -> Hint {
    hint("↑↓ scroll").essential()
}

pub(super) fn line(t: Theme, hints: &[Hint], width: usize) -> Line<'static> {
    // A leading cell is the only margin. First shorten labels and spacing,
    // then omit lower priorities from the right without reordering the rest.
    let fits = |labels: &[Hint], compact: bool, separator: &str| {
        let used = labels
            .iter()
            .map(|h| text::width(if compact { h.short } else { h.full }))
            .sum::<usize>();
        1 + used + labels.len().saturating_sub(1) * text::width(separator) <= width
    };
    let mut visible = hints.to_vec();
    // Keep a visual gap between adjacent groups whenever only secondary
    // hints would need to be left to Help.
    while !fits(&visible, true, " ")
        || (visible.iter().any(|h| h.priority == Priority::Secondary)
            && !fits(&visible, true, "  "))
    {
        // The last groups are the way out (stop, cancel, back or quit).
        // If only essential groups remain, keep those ahead of earlier
        // actions such as reopening a previous report during a rescan.
        let Some(priority) = visible.iter().map(|h| h.priority).min() else {
            return Line::default();
        };
        if priority == Priority::Essential {
            visible.remove(0);
        } else if let Some(i) = visible.iter().rposition(|h| h.priority == priority) {
            visible.remove(i);
        }
    }
    let (compact, sep) = [(false, " · "), (false, "  "), (true, " · "), (true, "  ")]
        .into_iter()
        .find(|&(short, sep)| fits(&visible, short, sep))
        .unwrap_or((true, " "));
    let mut spans = vec![Span::raw(" ")];
    for (i, h) in visible.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(sep, t.dim()));
        }
        let label = if compact { h.short } else { h.full };
        let (key, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
        spans.push(Span::styled(
            key,
            if h.danger {
                t.bold().patch(t.error())
            } else {
                t.accent()
            },
        ));
        spans.push(Span::styled(rest, t.dim()));
    }
    Line::from(spans)
}

/// Position is part of the status, never part of a key label.
pub(super) fn right(
    mut left: Line<'static>,
    right: String,
    width: usize,
    t: Theme,
) -> Line<'static> {
    let gap = width.saturating_sub(left.width() + text::width(&right));
    left.push_span(Span::raw(" ".repeat(gap)));
    left.push_span(Span::styled(right, t.dim()));
    left
}
