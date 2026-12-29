//! The directory explorer, and the entry row shared by every list.

use super::{Theme, completeness};
use crate::report::TreeStatus;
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
    /// Width of the label column (0 = none).
    pub label: usize,
    pub tree: usize,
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
            label: 0,
            tree: 0,
        }
    }

    /// [`Cols::for_width`] plus the label column when the explorer has (or
    /// is about to have) labels and the terminal is wide enough.
    pub fn for_app(app: &App, w: usize, bars: bool) -> Cols {
        let mut c = Cols::for_width(w, bars);
        let labels = app
            .data
            .as_ref()
            .is_some_and(|d| !matches!(d.analysis, crate::tui::app::AnalysisState::Failed(_)));
        if labels && !app.provisional() && w >= 80 {
            c.label = if w >= 120 { 22 } else { 16 };
        }

        if app.needs_tree(app.view) {
            c.tree = if w < 60 { 11 } else { 18 };
            c.extra = w >= 135;

            if w < 92 {
                c.label = 0;
            }
        }

        c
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
        if self.label > 0 {
            used += self.label + 1;
        }
        if self.extra {
            used += 21;
        }

        if self.tree > 0 {
            used += self.tree + 1;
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
        if self.label > 0 {
            s.push_str(&text::pad("Label", self.label + 1));
        }
        s.push_str(&text::pad(name, self.name_width(w)));
        if self.extra {
            s.push_str(&format!(
                " {} {}",
                text::rpad("Items", 9),
                text::pad("Modified", 10)
            ));
        }

        if self.tree > 0 {
            s.push_str(if self.tree == 11 {
                " Tree (UTC)"
            } else {
                " Tree modified"
            });
        }

        s
    }
}

/// The primary label of an entry as a short cell, and whether a rule
/// matched the entry itself (an inherited label is shown dim, with `↳`).
/// `~` marks an inferred label, `?` an ambiguous one, `+` further labels.
/// Reads the precomputed index only.
pub(super) fn tag_cell(app: &App, id: NodeId) -> Option<(String, bool)> {
    let an = app.analysis()?;
    let res = app.result()?;
    let t = an.classification.tag(res, id).ok()??;
    let r = t.rule();
    let mark = match t.confidence {
        crate::classify::Confidence::Recognized => "",
        crate::classify::Confidence::Inferred => "~",
        crate::classify::Confidence::Ambiguous => "?",
    };
    let more = if t.also > 0 { "+" } else { "" };
    Some((
        format!(
            "{}{}/{}{mark}{more}",
            if t.direct { "" } else { "↳ " },
            r.ecosystem.as_str(),
            r.kind.as_str()
        ),
        t.direct,
    ))
}

/// Explicit and inherited selection take precedence over marks below.
pub(super) fn sel_mark(app: &App, id: NodeId) -> char {
    if app.partial_selection(id).is_some() {
        '-'
    } else if app.is_selected(id) {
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
    let Some(d) = &app.data else {
        return Line::default();
    };
    let n = d.result.node(id);
    let st = d.projection.stats(&n);
    let status = d.projection.status(id);
    let show_size = app.sizes_visible() && !d.projection.unknown(Some(id));
    let v = app.measure.of(&st);
    let state = n.state();
    // Directory rows still report the lower bound from any observed children.
    let unknown = !state.skipped() && !n.has_meta() && !n.is_dir() && n.child_count() == 0;
    let show_share = show_size && !unknown && !d.projection.unknown(None);
    let incomplete = !st.complete();
    let mark = sel_mark(app, id);
    let warn = if status.is_some() || incomplete || st.errors > 0 {
        '!'
    } else {
        ' '
    };
    let size = match state {
        State::Excluded => "excluded".to_string(),
        State::OtherFs => "other fs".to_string(),
        State::AlreadyVisited => "visited".to_string(),
        _ if unknown => "unknown".to_string(),
        _ if !show_size => "?".into(),
        _ => text::size(v, incomplete),
    };
    let row = t.row(cursor);
    let mut spans = vec![
        Span::styled(mark.to_string(), row.mark),
        Span::styled(warn.to_string(), row.warning),
        Span::styled(
            format!("{} ", text::rpad(&size, SIZE_W)),
            if state.skipped() {
                row.secondary
            } else {
                t.plain()
            },
        ),
    ];
    if cols.bar > 0 {
        let frac = if !show_share || base == 0 {
            0.0
        } else {
            v as f64 / base as f64
        };
        spans.push(Span::styled(
            format!("{} ", text::bar(frac, cols.bar)),
            row.bar,
        ));
    }
    if cols.pct {
        let percent = if show_share {
            text::percent(v, base)
        } else {
            String::new()
        };
        spans.push(Span::styled(
            format!("{} ", text::rpad(&percent, 6)),
            row.secondary,
        ));
    }
    if cols.kind {
        spans.push(Span::styled(
            format!("{} ", text::pad(kind_label(n.kind()), 5)),
            row.secondary,
        ));
    }
    if cols.label > 0 {
        let (cell, direct) = tag_cell(app, id).unwrap_or_default();
        spans.push(Span::styled(
            format!("{} ", text::pad(&text::fit(&cell, cols.label), cols.label)),
            if direct { t.plain() } else { row.secondary },
        ));
    }
    let nw = cols.name_width(w);
    let name_style = if n.is_dir() { t.bold() } else { t.plain() };
    let annotated;
    let name = if let Some(status) = status {
        annotated = format!("[{status}] {name}");
        &annotated
    } else {
        name
    };
    spans.push(Span::styled(
        text::pad(&text::fit(name, nw), nw),
        name_style,
    ));
    if cols.extra {
        let items = if n.is_dir() && show_size {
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
            row.secondary,
        ));
    }

    if cols.tree > 0 {
        let (value, style) = match app.tree_time(id) {
            Some(time) if let Some(ns) = time.mtime_ns() => {
                let date = text::date(ns);

                if time.status == TreeStatus::Known {
                    (date, row.secondary)
                } else if cols.tree == 11 {
                    (format!("≥{date}"), row.warning)
                } else {
                    (format!("{date} partial"), row.warning)
                }
            }
            _ => ("unknown".into(), row.warning),
        };

        spans.push(Span::styled(format!(" {value}"), style));
    }

    row.finish(Line::from(spans), w)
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
        } => super::editor(
            "  / ",
            &app.query,
            usize::from(context.width).saturating_sub(text::width(&tag) + 1),
        ),
        _ if !app.query.is_empty() => format!("  / {}", text::display(app.query.as_bytes())),
        _ => String::new(),
    };
    let room = (context.width as usize).saturating_sub(text::width(&tag) + text::width(&input) + 1);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {}", text::fit_left(&crumb, room)), t.bold()),
            Span::styled(input, if t.retro() { t.accent() } else { t.mark() }),
            Span::styled(tag, t.warn()),
        ])),
        context,
    );

    let cols = Cols::for_app(app, w, true);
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
        if let Some(msg) = app.tree_notice() {
            f.render_widget(
                Paragraph::new(Span::styled(format!(" {msg}"), t.warn())),
                list,
            );
        }

        return;
    };
    if l.rows.is_empty() {
        let dir = app.explorer.dir.map(|d| res.node(d));
        let msg = match dir {
            Some(n) if n.state() == State::Unreadable => {
                " (not readable: contents unknown, not empty)".to_string()
            }
            Some(n) if n.state() == State::NotScanned => {
                " (not scanned: the scan was interrupted before reaching it)".to_string()
            }
            Some(n) if n.state().skipped() => format!(
                " (not entered: {})",
                crate::tui::app::state_label(n.state())
            ),
            _ if l.hidden > 0 => format!(" ({} entries hidden by filters)", l.hidden),
            _ if app.provisional() => " (no entries to show until refreshed)".to_string(),
            _ => " (empty directory)".to_string(),
        };
        f.render_widget(
            Paragraph::new(Span::styled(
                msg,
                if t.retro() && dir.is_some_and(|n| n.state() == State::Unreadable) {
                    t.error()
                } else {
                    t.dim()
                },
            )),
            list,
        );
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
