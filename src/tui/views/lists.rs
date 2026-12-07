//! Flat lists: largest files, global search results, the selection.

use super::Theme;
use super::explorer::{Cols, entry_line};
use crate::report::{format_bytes, format_ucount};
use crate::storage::NodeId;
use crate::tui::app::{App, Cursor, InputKind, Mode};
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Summary lines above the selection list.
pub(super) const SELECTION_HEADER_LINES: usize = 2;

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
    let ctx = match (&app.mode, &fs.text_input) {
        (
            Mode::Input {
                kind: InputKind::Threshold,
                error,
            },
            Some(input),
        ) => format!(
            " Threshold ({}): {}▏ {}",
            app.measure.label(),
            text::display(input.as_bytes()),
            error.as_deref().unwrap_or("e.g. 500MB, 1.5GB, 0 for all")
        ),
        _ => {
            let mut s = format!(
                " Regular files ≥ {} ({})",
                format_bytes(fs.min_size),
                app.measure.label()
            );
            match (&fs.list.rows, fs.list.pending) {
                (_, Some(_)) => s.push_str(" · searching…"),
                (Some(r), None) => s.push_str(&format!(
                    " · {} files · {} · {:.0?}",
                    format_ucount(r.rows.len() as u64),
                    format_bytes(r.value),
                    r.elapsed
                )),
                _ => {}
            }
            let editing = matches!(
                app.mode,
                Mode::Input {
                    kind: InputKind::Local,
                    ..
                }
            );
            if editing || !fs.text.is_empty() {
                s.push_str(&format!(
                    "  / {}{}",
                    text::display(fs.text.as_bytes()),
                    if editing { "▏" } else { "" }
                ));
            }
            s
        }
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            t.bold(),
        )),
        context,
    );
    let cols = Cols {
        bar: 0,
        kind: false,
        ..Cols::for_width(body.width as usize, false)
    };
    header(f, t, body, cols, "Path");
    let area = list_area(body, 1);
    match &fs.list.rows {
        Some(r) if r.rows.is_empty() => f.render_widget(
            Paragraph::new(Span::styled(
                " (no regular file at or above the threshold; t changes it)",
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
    let mut ctx = format!(
        " Search {}: {}{}  · type {} · ^N match {}",
        if s.by_path { "paths" } else { "names" },
        text::display(s.input.as_bytes()),
        if editing { "▏" } else { "" },
        s.kind.label(),
        if s.by_path { "path" } else { "name" },
    );
    if s.min_size > 0 {
        ctx.push_str(&format!(" · ≥ {}", format_bytes(s.min_size)));
    }
    match (&s.list.rows, s.list.pending, &s.error) {
        (_, _, Some(e)) => ctx.push_str(&format!(" · {e}")),
        (_, Some(_), _) => ctx.push_str(" · searching…"),
        (Some(r), None, _) => ctx.push_str(&format!(
            " · {} matches · {:.0?}",
            format_ucount(r.rows.len() as u64),
            r.elapsed
        )),
        _ => {}
    }
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            t.bold(),
        )),
        context,
    );
    let cols = Cols {
        bar: 0,
        ..Cols::for_width(body.width as usize, false)
    };
    header(f, t, body, cols, "Path");
    let area = list_area(body, 1);
    match &s.list.rows {
        Some(r) if r.rows.is_empty() => f.render_widget(
            Paragraph::new(Span::styled(" (no match)", t.dim())),
            area,
        ),
        Some(r) => draw_rows(f, app, t, area, &r.rows, s.list.cursor, cols),
        None => f.render_widget(
            Paragraph::new(Span::styled(
                " Type to search names in the whole scan (F or / to edit). Nothing is read from disk.",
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
                " Selected entries: candidates only, nothing on disk is changed",
                context.width as usize,
            )
            .into_owned(),
            t.bold(),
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
    let line2 = match (&sel.local, sel.pending) {
        _ if tt.selected == 0 => {
            " Space selects entries in any list; - removes; U clears.".to_string()
        }
        (_, Some(_)) => " Unique within the selection: computing…".to_string(),
        (Some(a), None) => {
            let mut s = format!(" Unique within the selection {}", text::size(a.unique, lb));
            if a.shared_in_scan > 0 {
                s.push_str(&format!(
                    " · {} also linked from outside it ({})",
                    format_bytes(a.shared_in_scan_bytes),
                    files(a.shared_in_scan)
                ));
            }
            if a.outside_scan > 0 {
                s.push_str(&format!(
                    " · {} linked from outside the scan ({})",
                    format_bytes(a.outside_scan_bytes),
                    files(a.outside_scan)
                ));
            }
            s
        }
        (None, None) => String::new(),
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(text::fit(&line1, w).into_owned()),
            Line::from(Span::styled(text::fit(&line2, w).into_owned(), t.dim())),
        ]),
        Rect::new(body.x, body.y, body.width, SELECTION_HEADER_LINES as u16),
    );
    let rest = list_area(body, SELECTION_HEADER_LINES as u16);
    let cols = Cols {
        bar: 0,
        ..Cols::for_width(w, false)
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

fn files(n: u64) -> String {
    format!("{} file{}", format_ucount(n), if n == 1 { "" } else { "s" })
}
