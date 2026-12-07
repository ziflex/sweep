//! The directory explorer, and the entry row shared by every list.

use super::{Theme, completeness};
use crate::storage::{NodeId, State};
use crate::tui::app::{App, InputKind, Mode};
use crate::tui::state::kind_label;
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Column set for a list width.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cols {
    pub bar: usize,
    pub pct: bool,
    pub kind: bool,
    pub extra: bool,
}

pub(super) const SIZE_W: usize = 11;

impl Cols {
    pub fn for_width(w: usize, bars: bool) -> Cols {
        Cols {
            bar: if !bars {
                0
            } else if w >= 110 {
                16
            } else if w >= 72 {
                10
            } else {
                0
            },
            pct: w >= 60,
            kind: w >= 52,
            extra: w >= 100,
        }
    }

    pub fn name_width(self, w: usize) -> usize {
        let mut used = 2 + SIZE_W + 1;
        if self.bar > 0 {
            used += self.bar + 1;
        }
        if self.pct {
            used += 7;
        }
        if self.kind {
            used += 6;
        }
        if self.extra {
            used += 21;
        }
        w.saturating_sub(used).max(4)
    }

    pub fn header(self, w: usize, name: &str) -> String {
        let mut s = format!("  {} ", text::rpad("Size", SIZE_W));
        if self.bar > 0 {
            s.push_str(&text::pad("", self.bar + 1));
        }
        if self.pct {
            s.push_str(&text::rpad("%", 6));
            s.push(' ');
        }
        if self.kind {
            s.push_str("Type  ");
        }
        s.push_str(&text::pad(name, self.name_width(w)));
        if self.extra {
            s.push_str(&format!(
                " {} {}",
                text::rpad("Items", 9),
                text::pad("Modified", 10)
            ));
        }
        s
    }
}

/// Selection mark of an entry: `*` selected, `+` inside a selected
/// directory.
pub(super) fn sel_mark(app: &App, id: NodeId) -> char {
    if app.is_selected(id) {
        '*'
    } else if app.selected_ancestor(id).is_some() {
        '+'
    } else {
        ' '
    }
}

#[allow(clippy::too_many_arguments)]
/// One entry row. `name` is already display-safe; `base` is the value the
/// bar and percentage are relative to.
pub(super) fn entry_line(
    app: &App,
    t: Theme,
    id: NodeId,
    name: &str,
    base: u64,
    cols: Cols,
    w: usize,
    cursor: bool,
) -> Line<'static> {
    let Some(res) = app.result() else {
        return Line::default();
    };
    let n = res.node(id);
    let st = n.stats();
    let v = app.measure.of(&st);
    let state = n.state();
    let incomplete = !st.complete();
    let mark = sel_mark(app, id);
    let warn = if incomplete || st.errors > 0 {
        '!'
    } else {
        ' '
    };
    let size = match state {
        State::Excluded => "excluded".to_string(),
        State::OtherFs => "other fs".to_string(),
        State::AlreadyVisited => "visited".to_string(),
        _ => text::size(v, incomplete),
    };
    let mut spans = vec![
        Span::styled(mark.to_string(), t.mark()),
        Span::styled(warn.to_string(), t.warn()),
        Span::styled(
            format!("{} ", text::rpad(&size, SIZE_W)),
            if state.skipped() { t.dim() } else { t.plain() },
        ),
    ];
    if cols.bar > 0 {
        let frac = if base == 0 {
            0.0
        } else {
            v as f64 / base as f64
        };
        spans.push(Span::styled(
            format!("{} ", text::bar(frac, cols.bar)),
            t.bar(),
        ));
    }
    if cols.pct {
        spans.push(Span::styled(
            format!("{} ", text::rpad(&text::percent(v, base), 6)),
            t.dim(),
        ));
    }
    if cols.kind {
        spans.push(Span::styled(
            format!("{} ", text::pad(kind_label(n.kind()), 5)),
            t.dim(),
        ));
    }
    let nw = cols.name_width(w);
    let name_style = if n.is_dir() { t.bold() } else { t.plain() };
    spans.push(Span::styled(
        text::pad(&text::fit(name, nw), nw),
        name_style,
    ));
    if cols.extra {
        let items = if n.is_dir() {
            crate::report::format_ucount(st.entries())
        } else {
            String::new()
        };
        spans.push(Span::styled(
            format!(
                " {} {}",
                text::rpad(&items, 9),
                text::pad(&text::date(n.mtime_ns()), 10)
            ),
            t.dim(),
        ));
    }
    let line = Line::from(spans);
    if cursor { line.style(t.cursor()) } else { line }
}

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let Some(res) = app.result() else { return };
    let w = body.width as usize;
    // Context: breadcrumb (left-truncated) and completeness tag.
    let crumb = app
        .explorer
        .dir
        .map(|d| {
            let mut p = Vec::new();
            res.node(d).path_bytes(&mut p);
            text::display_path(&p, &app.home)
        })
        .unwrap_or_default();
    let tag = completeness(app)
        .map(|(s, _)| format!("  {s}"))
        .unwrap_or_default();
    let input = match &app.mode {
        Mode::Input {
            kind: InputKind::Local,
            ..
        } => format!("  / {}▏", text::display(app.query.as_bytes())),
        _ if !app.query.is_empty() => format!("  / {}", text::display(app.query.as_bytes())),
        _ => String::new(),
    };
    let room = (context.width as usize).saturating_sub(text::width(&tag) + text::width(&input) + 1);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {}", text::fit_left(&crumb, room)), t.bold()),
            Span::styled(input, t.mark()),
            Span::styled(tag, t.warn()),
        ])),
        context,
    );

    let cols = Cols::for_width(w, true);
    let header = Rect::new(body.x, body.y, body.width, 1);
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&cols.header(w, "Name"), w).into_owned(),
            t.dim(),
        )),
        header,
    );
    let list = Rect::new(
        body.x,
        body.y + 1,
        body.width,
        body.height.saturating_sub(1),
    );
    let Some(l) = app.explorer.listing.as_ref() else {
        return;
    };
    if l.rows.is_empty() {
        let dir = app.explorer.dir.map(|d| res.node(d));
        let msg = match dir {
            Some(n) if n.state() == State::Unreadable => {
                " (not readable: contents unknown, not empty — see i for the error)".to_string()
            }
            Some(n) if n.state() == State::NotScanned => {
                " (not scanned: the scan was interrupted before reaching it)".to_string()
            }
            Some(n) if n.state().skipped() => format!(
                " (not entered: {})",
                crate::tui::app::state_label(n.state())
            ),
            _ if l.hidden > 0 => format!(" ({} entries hidden by filters; c clears)", l.hidden),
            _ => " (empty directory)".to_string(),
        };
        f.render_widget(Paragraph::new(Span::styled(msg, t.dim())), list);
        return;
    }
    let c = app.explorer.cursor;
    let end = (c.offset + list.height as usize).min(l.rows.len());
    let lines: Vec<Line<'static>> = l.rows[c.offset..end]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let n = res.node(*id);
            let mut name = text::display(n.name_bytes());
            if n.is_dir() {
                name.push('/');
            }
            entry_line(
                app,
                t,
                *id,
                &name,
                l.total,
                cols,
                w,
                c.offset + i == c.index,
            )
        })
        .collect();
    f.render_widget(Paragraph::new(lines), list);
}
