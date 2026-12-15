//! Flat lists: largest files, global search results, the selection.

use super::Theme;
use super::explorer::{Cols, entry_line};
use crate::report::{format_bytes, format_ucount};
use crate::storage::NodeId;
use crate::tui::app::{App, Cursor, InputKind, Mode};
use crate::tui::query::SelectionAccounting;
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Summary lines above the selection list.
pub(super) const SELECTION_HEADER_LINES: usize = 3;

fn path_name(app: &App, id: NodeId) -> String {
    let Some(res) = app.result() else {
        return String::new();
    };
    let mut p = Vec::new();
    res.node(id).path_bytes(&mut p);
    let mut s = text::display_path(&p, &app.home);
    if res.node(id).is_dir() {
        s.push('/');
    }
    s
}

/// Rows with paths fitted from the left (the file name stays visible).
fn draw_rows(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    area: Rect,
    rows: &[NodeId],
    c: Cursor,
    cols: Cols,
) {
    let w = area.width as usize;
    let base = app.result().map_or(0, |r| app.measure.of(r.totals()));
    let nw = cols.name_width(w);
    let end = (c.offset + area.height as usize).min(rows.len());
    let lines: Vec<Line<'static>> = rows[c.offset.min(end)..end]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            // A later hard link of a file: its allocation is attributed
            // to another path (unique 0).
            let link = app.result().is_some_and(|res| {
                let n = res.node(*id);
                !n.is_dir() && n.has_meta() && !n.counted()
            });
            let suffix = if link { " (link)" } else { "" };
            let mut name =
                text::fit_left(&path_name(app, *id), nw.saturating_sub(suffix.len())).into_owned();
            name.push_str(suffix);
            entry_line(app, t, *id, &name, base, cols, w, c.offset + i == c.index)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn header(f: &mut Frame<'_>, t: Theme, area: Rect, cols: Cols, name: &str) {
    let w = area.width as usize;
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&cols.header(w, name), w).into_owned(),
            t.dim(),
        )),
        Rect::new(area.x, area.y, area.width, 1),
    );
}

fn list_area(body: Rect, skip: u16) -> Rect {
    Rect::new(
        body.x,
        body.y + skip,
        body.width,
        body.height.saturating_sub(skip),
    )
}

pub(super) fn render_files(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let fs = &app.files;
    let w = context.width as usize;
    let ctx = match (&app.mode, &fs.text_input) {
        (
            Mode::Input {
                kind: InputKind::Threshold,
                ..
            },
            Some(input),
        ) => {
            let field = super::editor(&format!(" Threshold ({}): ", app.measure.label()), input, w);
            let example = " e.g. 500MB, 1.5GB, 0 for all";
            if text::width(&field) + example.len() <= w {
                format!("{field}{example}")
            } else {
                field
            }
        }
        (
            Mode::Input {
                kind: InputKind::Local,
                ..
            },
            _,
        ) => super::editor(" Filter: ", &fs.text, w),
        _ => {
            let mut s = format!(
                " Regular files ≥ {} ({})",
                format_bytes(fs.min_size),
                app.measure.label()
            );
            match (&fs.list.rows, fs.list.pending) {
                _ if fs.list.error.is_some() => s.push_str(&format!(
                    " · {}",
                    fs.list.error.as_deref().unwrap_or_default()
                )),
                (_, Some(_)) => s.push_str(" · searching…"),
                (Some(r), None) => s.push_str(&format!(
                    " · {} files · {} · {:.0?}",
                    format_ucount(r.rows.len() as u64),
                    format_bytes(r.value),
                    r.elapsed
                )),
                _ => {}
            }
            if !fs.text.is_empty() {
                s.push_str(&format!("  / {}", text::display(fs.text.as_bytes())));
            }
            s
        }
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            if t.retro()
                && (fs.list.error.is_some()
                    || matches!(app.mode, Mode::Input { error: Some(_), .. }))
            {
                t.error()
            } else {
                t.bold()
            },
        )),
        context,
    );
    let cols = Cols {
        bar: 0,
        kind: false,
        ..Cols::for_app(app, body.width as usize, false)
    };
    header(f, t, body, cols, "Path");
    let area = list_area(body, 1);
    match &fs.list.rows {
        Some(r) if r.rows.is_empty() => f.render_widget(
            Paragraph::new(Span::styled(
                " (no regular file at or above the threshold)",
                t.dim(),
            )),
            area,
        ),
        Some(r) => draw_rows(f, app, t, area, &r.rows, fs.list.cursor, cols),
        None => f.render_widget(Paragraph::new(Span::styled(" Searching…", t.dim())), area),
    }
}

pub(super) fn render_search(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let s = &app.search;
    let editing = matches!(
        app.mode,
        Mode::Input {
            kind: InputKind::Search,
            ..
        }
    );
    let label = if s.by_path {
        " Search paths: "
    } else {
        " Search names: "
    };
    let w = context.width as usize;
    let field = if editing {
        super::editor(label, &s.input, w)
    } else {
        format!("{label}{}", text::display(s.input.as_bytes()))
    };
    let mut ctx = format!("{field}  · type {}", s.kind.label());
    if s.min_size > 0 {
        ctx.push_str(&format!(" · ≥ {}", format_bytes(s.min_size)));
    }
    match (
        &s.list.rows,
        s.list.pending,
        s.error.as_ref().or(s.list.error.as_ref()),
    ) {
        (_, _, Some(e)) => ctx.push_str(&format!(" · {e}")),
        (_, Some(_), _) => ctx.push_str(" · searching…"),
        (Some(r), None, _) => ctx.push_str(&format!(
            " · {} matches · {:.0?}",
            format_ucount(r.rows.len() as u64),
            r.elapsed
        )),
        _ => {}
    }
    if editing && text::width(&field) >= w.saturating_sub(1) {
        ctx = field;
    }
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            if t.retro() && (s.error.is_some() || s.list.error.is_some()) {
                t.error()
            } else {
                t.bold()
            },
        )),
        context,
    );
    let cols = Cols {
        bar: 0,
        ..Cols::for_app(app, body.width as usize, false)
    };
    header(f, t, body, cols, "Path");
    let area = list_area(body, 1);
    match &s.list.rows {
        Some(r) if r.rows.is_empty() => {
            f.render_widget(Paragraph::new(Span::styled(" (no match)", t.dim())), area)
        }
        Some(r) => draw_rows(f, app, t, area, &r.rows, s.list.cursor, cols),
        None => f.render_widget(
            Paragraph::new(Span::styled(
                " Type to search names in the whole scan. Nothing is read from disk.",
                t.dim(),
            )),
            area,
        ),
    }
}

pub(super) fn render_selection(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let sel = &app.selection;
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(
                if app.sweep.available {
                    " Selected entries · Sweep permanently deletes after confirmation"
                } else {
                    " Selected entries · Sweep unavailable"
                },
                context.width as usize,
            )
            .into_owned(),
            if t.retro() && app.sweep.available {
                t.error()
            } else {
                t.bold()
            },
        )),
        context,
    );
    let w = body.width as usize;
    let tt = &sel.totals;
    let lb = tt.lower_bound;
    let line1 = format!(
        " {} selected ({} inside a selected directory, counted once) · logical {} · allocated {} (per path)",
        format_ucount(tt.selected as u64),
        format_ucount(tt.nested as u64),
        text::size(tt.logical, lb),
        text::size(tt.allocated, lb),
    );
    let (line2, line3) = match (&sel.local, sel.pending) {
        _ if tt.selected == 0 => (
            " Mark entries in a storage list.".to_string(),
            if sel.dropped.is_empty() {
                String::new()
            } else {
                format!(
                    " {} dropped by the last rescan",
                    format_ucount(sel.dropped.len() as u64)
                )
            },
        ),
        _ if sel.error.is_some() => (
            format!(
                " Unique within the selection: {}",
                sel.error.as_deref().unwrap_or_default()
            ),
            String::new(),
        ),
        (_, Some(_)) => (
            " Unique within the selection: computing…".to_string(),
            String::new(),
        ),
        (Some(a), None) => sharing_lines(a, lb || a.no_identity > 0, sel.dropped.len()),
        (None, None) => (String::new(), String::new()),
    };
    f.render_widget(
        Paragraph::new(vec![
            if t.retro() {
                let (count, rest) = line1.split_at(line1.find(" (").unwrap_or(line1.len()));
                super::fitted(
                    vec![
                        Span::styled(count.to_owned(), t.mark()),
                        Span::raw(rest.to_owned()),
                    ],
                    w,
                )
            } else {
                Line::from(text::fit(&line1, w).into_owned())
            },
            Line::from(Span::styled(
                text::fit(&line2, w).into_owned(),
                if t.retro() && sel.error.is_some() {
                    t.error()
                } else {
                    t.dim()
                },
            )),
            Line::from(Span::styled(text::fit(&line3, w).into_owned(), t.dim())),
        ]),
        Rect::new(body.x, body.y, body.width, SELECTION_HEADER_LINES as u16),
    );
    let rest = list_area(body, SELECTION_HEADER_LINES as u16);
    let cols = Cols {
        bar: 0,
        ..Cols::for_app(app, w, false)
    };
    header(f, t, rest, cols, "Path");
    let area = list_area(rest, 1);
    if sel.rows.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(" (nothing selected)", t.dim())),
            area,
        );
        return;
    }
    draw_rows(f, app, t, area, &sel.rows, sel.cursor, cols);
}

/// The selection-local accounting in plain words: what the scan observed
/// (exact) separately from what the link counts suggest (inferred) and
/// what cannot be stated (uncertain). Never "reclaimable".
fn sharing_lines(a: &SelectionAccounting, lb: bool, dropped: usize) -> (String, String) {
    let mut l2 = format!(" Unique within the selection {}", text::size(a.unique, lb));
    if a.shared_observed.identities > 0 {
        l2.push_str(&format!(
            " · {} also linked from outside it ({})",
            format_bytes(a.shared_observed.bytes),
            files(a.shared_observed.identities)
        ));
    }
    if a.no_identity > 0 {
        l2.push_str(&format!(
            " · {} without metadata (size unknown)",
            entries(a.no_identity)
        ));
    }
    let mut l3: Vec<String> = Vec::new();
    if a.external.identities > 0 {
        l3.push(format!(
            "{} has {} more link{} not observed by this scan{} ({})",
            format_bytes(a.external.bytes),
            format_ucount(a.external_links),
            if a.external_links == 1 { "" } else { "s" },
            if a.scan_incomplete {
                " (perhaps in unread parts)"
            } else {
                ""
            },
            files(a.external.identities)
        ));
    }
    if a.uncertain.identities > 0 {
        l3.push(format!(
            "{} sharing uncertain: link counts changed during the scan or identity is weak ({})",
            format_bytes(a.uncertain.bytes),
            files(a.uncertain.identities)
        ));
    }
    if dropped > 0 {
        l3.push(format!(
            "{} dropped by the last rescan",
            format_ucount(dropped as u64)
        ));
    }
    let l3 = if l3.is_empty() {
        String::new()
    } else {
        format!(" {}", l3.join(" · "))
    };
    (l2, l3)
}

fn entries(n: u64) -> String {
    format!(
        "{} entr{}",
        format_ucount(n),
        if n == 1 { "y" } else { "ies" }
    )
}

fn files(n: u64) -> String {
    format!("{} file{}", format_ucount(n), if n == 1 { "" } else { "s" })
}
