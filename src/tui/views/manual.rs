//! Manual confirmation and report. Only visible rows need path formatting.
use super::footer::{self, Hint, hint, scroll};
use super::{App, Frame, Line, Paragraph, Rect, Span, Theme, details, text};
use crate::report::format_bytes;
use crate::tui::sweep::{Page, Preview, Sweep};

pub(in crate::tui) fn manual_width(width: u16) -> usize {
    usize::from(width.saturating_sub(2)).max(1)
}

pub(in crate::tui) fn manual_height((w, h): (u16, u16)) -> usize {
    usize::from(super::body_rect(Rect::new(0, 0, w, h)).height)
}

pub(in crate::tui) fn sweep_lines(s: &Sweep, size: (u16, u16)) -> Vec<String> {
    let w = manual_width(size.0);
    let wrap = |value: &str| details::wrap(value, w);
    match s.page {
        Page::Blocked => s.blocked.iter().flat_map(|item| wrap(item)).collect(),
        Page::Report => {
            let Some(r) = &s.record else { return vec![] };
            let mut lines = vec![r.counts.clone()];
            if !r.detail.is_empty() {
                lines.push(r.detail.clone());
            }
            lines.push("Operation order".into());
            lines
        }
        Page::Confirm => s
            .preview
            .as_ref()
            .map_or_else(Vec::new, |p| preview_lines(p, size.0)),
        _ => vec![],
    }
}

pub(in crate::tui) fn preview_lines(p: &Preview, width: u16) -> Vec<String> {
    let wrap = |value: &str| details::wrap(value, manual_width(width));
    let mut lines = wrap(&format!(
        "Snapshot · {} logical · {} allocated per path",
        format_bytes(p.stats.logical),
        format_bytes(p.stats.allocated)
    ));
    lines.extend(wrap("Space released is unknown."));
    lines.push("Selected roots · includes hidden items".into());
    for root in &p.roots {
        lines.extend(wrap(root));
    }
    lines.extend(wrap(
        "Protection checks passed. Entries will be checked again.",
    ));
    if !p.warnings.is_empty() {
        lines.push("Classification · advisory".into());
        for warning in &p.warnings {
            lines.extend(wrap(warning));
        }
    }
    lines
}

fn buttons(t: Theme, delete: bool) -> Line<'static> {
    let (cancel, remove) = if delete {
        (" Cancel", "[ Delete permanently ]")
    } else {
        ("[ Cancel ]", "Delete permanently")
    };
    Line::from(vec![
        Span::raw(" "),
        Span::styled(cancel, if delete { t.plain() } else { t.cursor() }),
        Span::raw("    "),
        Span::styled(
            remove,
            if delete {
                t.cursor().patch(t.row(true).error)
            } else {
                t.error()
            },
        ),
    ])
}

fn report_status(a: &App, t: Theme, room: usize) -> (Line<'static>, Vec<Hint>) {
    let s = &a.sweep;
    let mut keys = vec![scroll()];
    let (status, short, style) = if s.refreshing {
        if a.phase == super::Phase::Cancelling {
            keys.push(hint("Ctrl+C quit"));
        } else {
            keys.push(hint("x/Ctrl+C stop"));
        }
        let phase = a.phase.label();
        (
            format!("Refreshing · {phase} · {:.0}s", a.elapsed().as_secs_f64()),
            format!("Refresh · {phase}"),
            t.dim(),
        )
    } else if a.data.is_none() {
        let short = if a.scanner_lost {
            "Unavailable · restart Sweep"
        } else {
            keys.push(hint("r retry refresh").compact("r retry"));
            if matches!(&a.phase, super::Phase::Failed(message) if message == "Refresh cancelled") {
                "Refresh cancelled · unavailable"
            } else {
                "Refresh failed · unavailable"
            }
        };
        (
            s.refresh.clone().unwrap_or_default(),
            short.to_string(),
            t.error(),
        )
    } else {
        keys.push(hint("Enter/Esc return"));
        let incomplete = a.data.as_ref().is_some_and(|d| !d.complete());
        (
            s.refresh.clone().unwrap_or_default(),
            if incomplete {
                "Incomplete · lower bounds"
            } else {
                "Measurements refreshed"
            }
            .to_string(),
            if incomplete { t.warn() } else { t.plain() },
        )
    };
    keys.push(hint("q quit").essential());
    let value = if text::width(&status) < room {
        status
    } else {
        short
    };
    (Line::styled(format!(" {value}"), style), keys)
}

pub(super) fn render(f: &mut Frame<'_>, a: &App, t: Theme, area: Rect) {
    let s = &a.sweep;
    let w = area.width as usize;
    let layout = footer::layout(area);
    let body = super::body_rect(area);
    let line = |value: &str, style| Line::styled(format!(" {}", text::fit(value, w - 1)), style);
    if matches!(s.page, Page::Preparing | Page::Running) {
        let mut rows = vec![
            if s.page == Page::Preparing {
                line(" Sweep · checking selection ", t.cursor())
            } else {
                line(
                    " Sweep · permanent deletion ",
                    t.cursor().patch(t.row(true).error),
                )
            },
            line(&s.progress, t.bold()),
        ];
        if s.cancelling {
            rows.push(line("Cancellation requested", t.warn()));
        }
        for (value, style) in [(&s.counts, t.mark()), (&s.current, t.plain())] {
            rows.extend(details::wrap(value, w - 2).iter().map(|x| line(x, style)));
        }
        let keys = if s.cancelling {
            hint("Ctrl+C quits")
        } else {
            hint("x/Esc/q/n/Ctrl+C cancel")
        };
        f.render_widget(Paragraph::new(rows), layout.content);
        f.render_widget(
            Paragraph::new(line("A running call can still finish.", t.warn())),
            layout.status,
        );
        f.render_widget(Paragraph::new(footer::line(t, &[keys], w)), layout.keys);
        return;
    }

    let report = s.page == Page::Report;
    let len = s.lines.len()
        + if report {
            s.record.as_ref().map_or(0, |r| r.len())
        } else {
            0
        };
    let top = if report { s.report_top.item } else { s.scroll };
    let current = top.saturating_add(1).min(len);
    let wide = format!("{current} / {len}");
    let compact = format!("{current}/{len}");
    let (title, subtitle, status, keys) = match s.page {
        Page::Confirm => {
            let Some(p) = &s.preview else { return };
            let mut summary = format!(
                "{} {} · {} {} · {} {}",
                p.total,
                if p.total == 1 { "entry" } else { "entries" },
                p.roots.len(),
                if p.roots.len() == 1 { "root" } else { "roots" },
                p.warnings.len(),
                if p.warnings.len() == 1 {
                    "warning"
                } else {
                    "warnings"
                },
            );
            if text::width(&summary) >= w {
                summary = format!(
                    "{} warnings · {} entries · {} roots",
                    p.warnings.len(),
                    p.total,
                    p.roots.len()
                );
            }
            (
                line("PERMANENT DELETION · NO UNDO", t.error()),
                line(
                    &summary,
                    if p.warnings.is_empty() {
                        t.bold()
                    } else {
                        t.bold().patch(t.warn())
                    },
                ),
                buttons(t, s.delete),
                vec![
                    scroll(),
                    hint("←→ choose"),
                    hint("Enter select").compact("Enter").danger(s.delete),
                    hint("Esc cancel").essential(),
                ],
            )
        }
        Page::Report => {
            let Some(r) = &s.record else { return };
            let (status, keys) = report_status(a, t, w.saturating_sub(compact.len() + 1));
            let style = match r.outcome {
                "Completed" => t.bold(),
                "Cancelled" => t.warn(),
                _ => t.error(),
            };
            (
                line("Sweep report", t.cursor()),
                line(r.outcome, style),
                status,
                keys,
            )
        }
        Page::Blocked => (
            line("Sweep blocked", t.error()),
            line(
                &format!("{} selected · Nothing deleted", a.selection.set.len()),
                t.bold(),
            ),
            line("Marks retained", t.mark()),
            vec![
                scroll(),
                hint("4 Selection").compact("4 marks"),
                hint("r rescan").compact("r scan"),
                hint("Enter/Esc return")
                    .compact("Enter/Esc back")
                    .essential(),
            ],
        ),
        _ => return,
    };
    // Reserve the larger button footprint in both focus states. If even
    // compact digits would obscure the controls, use the fixed header.
    let used = if s.page == Page::Confirm {
        buttons(t, true).width()
    } else {
        status.width()
    };
    let (title, status) = if used + wide.len() < w {
        (title, footer::right(status, wide, w, t))
    } else if used + compact.len() < w {
        (title, footer::right(status, compact, w, t))
    } else {
        let heading = if title.width() + compact.len() < w || s.page != Page::Confirm {
            title
        } else {
            // The confirm heading is longer than either of the others.
            line("DELETE · NO UNDO", t.error())
        };
        (footer::right(heading, compact, w, t), status)
    };
    f.render_widget(Paragraph::new(vec![title, subtitle]), layout.content);
    let rows = if report {
        s.report_rows((area.width, area.height))
            .into_iter()
            .map(|part| line(&part, t.plain()))
            .collect::<Vec<_>>()
    } else {
        s.lines
            .iter()
            .skip(top)
            .take(body.height as usize)
            .map(|part| {
                line(
                    part,
                    if s.page == Page::Blocked {
                        t.warn()
                    } else {
                        t.plain()
                    },
                )
            })
            .collect()
    };
    f.render_widget(Paragraph::new(rows), body);
    f.render_widget(Paragraph::new(status), layout.status);
    f.render_widget(Paragraph::new(footer::line(t, &keys, w)), layout.keys);
}
