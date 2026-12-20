//! The overview: scan totals, volumes and the requested locations.

use super::explorer::{Cols, SIZE_W, sel_mark};
use super::{Theme, completeness};
use crate::platform::Volume;
use crate::report::{self, format_bytes, format_ucount};
use crate::storage::RootStatus;
use crate::tui::app::{App, Loaded, OverviewRow};
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::os::unix::ffi::OsStrExt;

/// Summary lines above the list.
pub(super) const HEADER_LINES: usize = 4;

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let Some(d) = app.data.as_ref() else { return };
    let w = body.width as usize;
    let res = &d.result;
    let title = if d.default_targets() {
        let count = if app.provisional() {
            "shown"
        } else {
            "present"
        };
        let absent = if d.not_present.is_empty() {
            String::new()
        } else {
            format!(", {} absent", d.not_present.len())
        };
        format!(" Default targets ({} {count}{absent})", d.rows.len())
    } else {
        format!(" Requested locations ({})", d.rows.len())
    };
    let tag = completeness(app)
        .map(|(s, _)| format!("  {s}"))
        .unwrap_or_default();
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(title, t.bold()),
            Span::styled(tag, t.warn()),
        ])),
        context,
    );

    let tot = d.projection.totals(res);
    let lb = !d.complete();
    let header: Vec<Line<'static>> = if app.provisional() {
        let measured = app.sizes_visible() && !d.projection.unknown(None);
        let summary = if measured {
            format!(
                " Estimated {} entries · {} files · {} dirs",
                format_ucount(tot.entries()),
                format_ucount(tot.files),
                format_ucount(tot.dirs)
            )
        } else {
            " Entry counts and sizes need a fresh scan".into()
        };
        let sizes = if measured {
            let unique = if d.projection.unique_pending() {
                "pending".into()
            } else {
                text::size(tot.unique, lb)
            };
            format!(
                " Allocated {} · logical {} · unique {unique}",
                text::size(tot.allocated, lb),
                text::size(tot.logical, lb)
            )
        } else {
            String::new()
        };
        vec![
            Line::raw(summary),
            Line::raw(sizes),
            Line::styled(" Based on the previous scan and report", t.dim()),
            Line::styled(exclusions(d), t.dim()),
        ]
    } else {
        let info = res.info();
        let state = if info.interrupted {
            (
                "INTERRUPTED: partial result, figures are lower bounds".to_string(),
                true,
            )
        } else if !d.complete() {
            (
                format!(
                    "INCOMPLETE: {}; ≥ marks lower bounds",
                    incomplete_reasons(d)
                ),
                true,
            )
        } else {
            ("complete".to_string(), false)
        };
        let (volume, note) = volume_lines(d, w, t, app.platform);
        vec![
            Line::from(vec![
                Span::raw(format!(
                    " Scanned {} entries in {} · ",
                    format_ucount(tot.entries()),
                    crate::report::units::go_duration(crate::report::units::round_ns(
                        u64::try_from(info.duration.as_nanos()).unwrap_or(u64::MAX),
                        10_000_000,
                    ))
                )),
                Span::styled(state.0, if state.1 { t.warn() } else { t.dim() }),
            ]),
            Line::from(Span::raw(text::fit(
                &format!(
                    " Allocated {} · logical {} · unique {} · {} files · {} dirs (overlaps counted once)",
                    text::size(tot.allocated, lb),
                    text::size(tot.logical, lb),
                    text::size(tot.unique, lb),
                    format_ucount(tot.files),
                    format_ucount(tot.dirs)
                ),
                w,
            ).into_owned())),
            volume,
            note,
        ]
    };
    let hdr = Rect::new(body.x, body.y, body.width, HEADER_LINES as u16);
    f.render_widget(Paragraph::new(header), hdr);

    let cols = Cols {
        kind: false,
        extra: false,
        ..Cols::for_width(w, true)
    };
    let colh = Rect::new(body.x, body.y + HEADER_LINES as u16, body.width, 1);
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&cols.header(w, "Location"), w).into_owned(),
            t.dim(),
        )),
        colh,
    );
    let list_y = body.y + HEADER_LINES as u16 + 1;
    let list = Rect::new(
        body.x,
        list_y,
        body.width,
        body.height.saturating_sub(HEADER_LINES as u16 + 1),
    );
    if d.rows.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(
                if app.provisional() {
                    " (no locations to show until refreshed)"
                } else {
                    " (no location was found to scan)"
                },
                t.dim(),
            )),
            list,
        );
        return;
    }
    let base = app.measure.of(tot);
    let c = app.overview;
    let end = (c.offset + list.height as usize).min(d.rows.len());
    let lines: Vec<Line<'static>> = d.rows[c.offset..end]
        .iter()
        .enumerate()
        .map(|(i, row)| row_line(app, d, t, row, base, cols, w, c.offset + i == c.index))
        .collect();
    f.render_widget(Paragraph::new(lines), list);
}

#[allow(clippy::too_many_arguments)]
fn row_line(
    app: &App,
    d: &Loaded,
    t: Theme,
    row: &OverviewRow,
    base: u64,
    cols: Cols,
    w: usize,
    cursor: bool,
) -> Line<'static> {
    let name = d.root_name(row.root, &app.home);
    let r = &d.result.roots()[row.root];
    let path = r
        .path
        .as_deref()
        .unwrap_or(&r.requested)
        .as_os_str()
        .as_bytes();
    let label = d.labels.get(row.root);
    let mut detail = String::new();
    if let Some(l) = label {
        detail.push_str(&format!(
            "{} · {}",
            l.category,
            text::display_path(path, &app.home)
        ));
    }
    let note = match row.status {
        RootStatus::Scanned => None,
        RootStatus::Covered => Some(format!(
            "included in {}",
            row.via
                .map_or_else(|| "another location".into(), |j| d.root_name(j, &app.home))
        )),
        RootStatus::Duplicate => Some(format!(
            "same as {}",
            row.via
                .map_or_else(|| "another location".into(), |j| d.root_name(j, &app.home))
        )),
        RootStatus::Missing => Some("missing".into()),
        RootStatus::Inaccessible => Some(format!(
            "inaccessible: {}",
            r.issue
                .map_or_else(|| "unknown error".into(), |i| i.err.reason())
        )),
        RootStatus::NotScanned => Some("not scanned (interrupted)".into()),
    };
    let dependent = matches!(row.status, RootStatus::Covered | RootStatus::Duplicate);
    match row.node {
        Some(id)
            if !matches!(
                row.status,
                RootStatus::Inaccessible | RootStatus::NotScanned
            ) =>
        {
            let mut full = name.clone();
            if let Some(n) = &note {
                full = format!("{full}  ({n})");
            }
            if !detail.is_empty() {
                full = format!("{full}  {detail}");
            }
            let mut line = super::explorer::entry_line(app, t, id, &full, base, cols, w, cursor);
            if dependent && !cursor {
                line = line.style(t.dim());
            }
            line
        }
        _ => {
            let mark = row.node.map_or(' ', |id| sel_mark(app, id));
            let s = format!(
                "{mark}! {} {}  ({})  {}",
                text::rpad("?", SIZE_W),
                name,
                note.unwrap_or_default(),
                detail
            );
            let styles = t.row(cursor);
            let fitted = text::fit(&s, w);
            let line = if t.retro() {
                let status = if row.status == RootStatus::Inaccessible {
                    styles.error
                } else {
                    styles.warning
                };
                Line::from(vec![
                    Span::styled(mark.to_string(), styles.mark),
                    Span::styled(fitted[1..].to_owned(), status),
                ])
            } else {
                Line::from(Span::styled(fitted.into_owned(), t.warn()))
            };
            styles.finish(line, w)
        }
    }
}

pub(super) fn free_now(v: &Volume) -> String {
    format!(
        "Free now {} of {}",
        format_bytes(v.available),
        format_bytes(v.total)
    )
}

/// Keep the figures whole even at 40 columns. Help lists every full mount.
fn volume_lines(
    d: &Loaded,
    w: usize,
    t: Theme,
    platform: crate::platform::Platform,
) -> (Line<'static>, Line<'static>) {
    const OVERLAP: &str = " Estimate includes Free now.";
    let dim = |s: &str| Line::styled(text::fit(s, w).into_owned(), t.dim());
    let mut note = exclusions(d);
    let Some(volumes) = &d.volumes else {
        return (dim(" Volumes: looking up…"), dim(&note));
    };
    // Lead with a mount that can be written to. Basic flags only, so the
    // headline stays put when the optional estimates arrive.
    let Some(v) = volumes
        .iter()
        .find(|v| v.local && !v.read_only)
        .or_else(|| volumes.first())
    else {
        return (dim(" Volumes: unavailable"), dim(&note));
    };
    let prefix = format!(" {} · ", free_now(v));
    let mut suffix = if volumes.len() > 1 {
        format!(" +{}", volumes.len() - 1)
    } else {
        String::new()
    };
    let mut mount = text::display(v.mount_point.as_os_str().as_bytes());
    let room = w.saturating_sub(text::width(&prefix) + text::width(&suffix));
    if text::width(&mount) > room
        && let Some(name) = v.mount_point.file_name()
    {
        mount = format!("…/{}", text::display(name.as_bytes()));
    }
    let estimate =
        report::important_estimate(v).map(|s| format!("{} {s}", report::IMPORTANT_LABEL));
    let mut inline = false;
    if let Some(label) = &estimate
        && text::width(&mount) + 3 + text::width(label) <= room
    {
        suffix.push_str(&format!(" · {label}"));
        inline = true;
    }
    let name = text::fit_left(&mount, room);
    let line = Line::from(vec![
        Span::styled(prefix, t.bold()),
        Span::styled(name.into_owned(), t.plain()),
        Span::styled(suffix, t.dim()),
    ]);
    if note.is_empty() {
        note = if let Some(estimate) = estimate.filter(|_| !inline) {
            let mut s = format!(" {estimate}");
            let explanation = " · Includes space macOS may free";
            if text::width(&s) + text::width(explanation) <= w {
                s.push_str(explanation);
            }
            s
        } else if volumes.len() > 1 {
            let mut s = String::from(" ? for all volumes and free space");
            if inline && text::width(&s) + 2 + text::width(OVERLAP) <= w {
                s.push_str(" ·");
                s.push_str(OVERLAP);
            }
            s
        } else {
            // What Free now leaves out, at most one line.
            let (full, short) = match platform {
                crate::platform::Platform::Darwin => {
                    (report::MACOS_SPACE, " macOS may count caches it can clear")
                }
                crate::platform::Platform::Linux => {
                    (report::LINUX_SPACE, " Reserved space is not in Free now")
                }
            };
            if text::width(full) < w {
                let mut s = format!(" {full}");
                if inline && text::width(&s) + text::width(OVERLAP) <= w {
                    s.push_str(OVERLAP);
                }
                s
            } else {
                short.into()
            }
        };
    } else if let Some(estimate) = estimate.filter(|_| !inline) {
        // Exclusions keep their line; add the estimate, or a pointer to
        // Help, only where it fits whole.
        for extra in [format!(" · {estimate}"), " · ? estimate".into()] {
            if text::width(&note) + text::width(&extra) <= w {
                note.push_str(&extra);
                break;
            }
        }
    }
    (line, dim(&note))
}

fn exclusions(d: &Loaded) -> String {
    if d.request.exclude_raw.is_empty() {
        return String::new();
    }
    format!(
        " excluding {}",
        d.request
            .exclude_raw
            .iter()
            .map(|e| text::display(e.as_bytes()))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Why a (non-interrupted) result is incomplete, counted per cause.
fn incomplete_reasons(d: &Loaded) -> String {
    let tot = d.result.totals();
    let count = |st: RootStatus| d.result.roots().iter().filter(|r| r.status == st).count();
    let mut parts = Vec::new();
    let unread = tot.unreadable + tot.not_scanned;
    if unread > 0 {
        parts.push(format!(
            "{} location{} could not be read",
            format_ucount(unread),
            if unread == 1 { "" } else { "s" }
        ));
    }
    let inaccessible = count(RootStatus::Inaccessible);
    if inaccessible > 0 {
        parts.push(format!(
            "{inaccessible} requested location{} inaccessible",
            plural_verb(inaccessible)
        ));
    }
    if !d.default_targets() {
        let missing = count(RootStatus::Missing);
        if missing > 0 {
            parts.push(format!(
                "{missing} requested location{} missing",
                plural_verb(missing)
            ));
        }
    }
    if parts.is_empty() {
        parts.push("some data could not be read".into());
    }
    parts.join(", ")
}

fn plural_verb(n: usize) -> &'static str {
    if n == 1 { " is" } else { "s are" }
}
