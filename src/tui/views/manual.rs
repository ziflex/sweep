//! Manual confirmation and report. Only visible rows need path formatting.
use super::footer::{self, Hint, hint, scroll};
use super::{App, Frame, Line, Paragraph, Rect, Span, Theme, details, text};
use crate::report::format_bytes;
use crate::tui::sweep::{Outcome, Page, Preview, ReportState, Sweep};

pub(in crate::tui) fn manual_width(width: u16) -> usize {
    usize::from(width.saturating_sub(2)).max(1)
}

fn caution(width: u16, sweep: &Sweep) -> impl Iterator<Item = &'static str> {
    let pipe = sweep.preview.as_ref().is_some_and(|p| p.pipes > 0);
    let notes = general_caution(width);

    // Even at 40×10 keep one scrollable row below the fixed warnings.
    notes
        .iter()
        .copied()
        .chain(pipe.then_some("Removing pipe names can disrupt jobs."))
}

fn general_caution(width: u16) -> &'static [&'static str] {
    const FULL: &str = "Pause builds and file syncing first. A stop won't undo earlier deletions.";
    const BRANCH: &str = "Sweep may skip changed folders or denied items and delete other entries.";
    if manual_width(width) >= FULL.len().max(BRANCH.len()) {
        &[FULL, BRANCH]
    } else {
        &[
            "Pause builds and file syncing first.",
            "A stop won't undo earlier deletions.",
            "Sweep may skip changed folders or",
            "denied items and delete other entries.",
        ]
    }
}

pub(in crate::tui) fn manual_height((w, h): (u16, u16), sweep: &Sweep) -> usize {
    let height = usize::from(super::body_rect(Rect::new(0, 0, w, h)).height);
    if sweep.page == Page::Confirm {
        height.saturating_sub(caution(w, sweep).count())
    } else {
        height
    }
}

pub(in crate::tui) fn sweep_lines(s: &Sweep, size: (u16, u16)) -> Vec<String> {
    match s.page {
        Page::Blocked => s.blocked.clone(),
        Page::Report => {
            let Some(r) = &s.record else { return vec![] };
            let mut lines = vec![r.counts.clone()];
            if !r.detail.is_empty() {
                lines.push(r.detail.clone());
            }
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

    if p.includes_temp {
        lines.extend(wrap("Temporary files may still be in use."));
    }

    if p.pipes > 0 || !p.warnings.is_empty() {
        let (_, overflow) = confirmation_counts(p, usize::from(width.saturating_sub(1)));
        lines.extend(overflow);
    }

    lines.push("Selected roots · includes hidden items".into());
    for root in &p.roots {
        lines.extend(wrap(root));
    }
    if !p.warnings.is_empty() {
        lines.push("Classification · advisory".into());
        for warning in &p.warnings {
            lines.extend(wrap(warning));
        }
    }
    lines
}

// Keep the pipe count or classification notice in the fixed header.
// Move any counts that do not fit to the scrollable review.
fn confirmation_counts(p: &Preview, room: usize) -> (String, Vec<String>) {
    let entries = format!(
        "{} {}",
        p.total,
        if p.total == 1 { "entry" } else { "entries" }
    );
    let n = p.roots.len();
    let roots = format!("{n} {}", if n == 1 { "root" } else { "roots" });
    let mut counts = format!("{entries} · {roots}");
    let mut overflow = Vec::new();

    if p.pipes > 0 {
        let pipes = format!(
            "{} named pipe{}",
            p.pipes,
            if p.pipes == 1 { "" } else { "s" }
        );
        let full = format!("{counts} · {pipes}");

        if text::width(&full) <= room {
            counts = full;
        } else {
            counts = pipes;
            overflow.extend([entries, roots]);
        }
    }

    let n = p.warnings.len();

    if n == 0 {
        return (counts, overflow);
    }

    // Classification advice is separate from the risks of every removal.
    // Its absence is not a label.
    let labels = if p.classified {
        format!("{n} label {}", if n == 1 { "warning" } else { "warnings" })
    } else {
        "classification unavailable".to_owned()
    };
    let full = format!("{counts} · {labels}");

    if text::width(&full) <= room {
        counts = full;
    } else if p.pipes > 0 {
        overflow.push(labels);
    } else {
        overflow.push(counts);
        counts = labels;
    }

    (counts, overflow)
}

fn buttons(t: Theme, delete: bool) -> Line<'static> {
    let (cancel, remove) = if delete {
        ("Cancel", "[ Delete ]")
    } else {
        ("[ Cancel ]", "Delete")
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

/// Navigation depends on the rendered report, independently of refresh.
/// Keep the back action readable even at 40 columns.
fn report_status(a: &App, t: Theme, room: usize) -> (Line<'static>, &'static str, Vec<Hint>) {
    let mut keys = vec![scroll(), hint("1 Overview").essential()];
    let back = if a.sweep.replay {
        "Enter/Esc back"
    } else {
        "Enter Overview · Esc back"
    };
    let elapsed = a.elapsed().as_secs_f64();
    let (status, short, style, guidance) = match a.report_state() {
        ReportState::Refreshing => {
            keys.push(hint("x/Ctrl+C stop").compact("x stop").essential());
            let phase = match a.phase {
                super::Phase::Discovering => "discovering",
                super::Phase::Scanning(crate::scanner::Phase::Resolving) => "resolving",
                _ => a.phase.label(),
            };
            (
                format!("Refreshing · {phase} · {elapsed:.0}s"),
                format!("Refreshing · {elapsed:.0}s"),
                t.dim(),
                // The compact shortcut row only has room for x.
                if a.size.0 >= 42 {
                    back
                } else if a.sweep.replay {
                    "Enter/Esc back · Ctrl+C stop"
                } else {
                    "Enter Overview · Esc back · Ctrl+C stop"
                },
            )
        }
        ReportState::Stopping => (
            format!("Stopping refresh · {elapsed:.0}s"),
            "Stopping refresh".into(),
            t.warn(),
            back,
        ),
        ReportState::Ready => {
            keys.push(
                hint(if a.sweep.replay {
                    "Enter/Esc back"
                } else {
                    "Esc back"
                })
                .compact("Esc back"),
            );
            if a.data.as_ref().is_some_and(|d| d.complete()) {
                (
                    "Measurements refreshed".into(),
                    "Measurements refreshed".into(),
                    t.plain(),
                    if a.sweep.replay {
                        "Enter/Esc back · New marks are kept"
                    } else {
                        "Enter opens Overview · Space to mark"
                    },
                )
            } else {
                (
                    "Refreshed · incomplete measurements".into(),
                    "Incomplete · lower bounds".into(),
                    t.warn(),
                    if a.sweep.replay {
                        "Enter/Esc back · ≥ marks lower bounds"
                    } else {
                        "Enter Overview · ≥ marks lower bounds"
                    },
                )
            }
        }
        ReportState::Retry => {
            keys.push(hint("r retry refresh").compact("r retry").essential());
            let reason = match &a.phase {
                super::Phase::Failed(reason) => reason.as_str(),
                _ => "Refresh failed",
            };
            (
                format!("Refresh incomplete · {reason}"),
                "Refresh incomplete".into(),
                t.error(),
                back,
            )
        }
        ReportState::ScannerStopped => (
            "Refresh incomplete · Scanner stopped · Restart Sweep".into(),
            "Refresh incomplete · Restart Sweep".into(),
            t.error(),
            back,
        ),
    };
    // While stopping, the next Ctrl+C quits instead of stopping again.
    keys.push(if a.report_state() == ReportState::Stopping {
        hint("q/Ctrl+C quit").essential()
    } else {
        hint("q quit").essential()
    });
    let value = if text::width(&status) < room {
        status
    } else {
        short
    };
    (Line::styled(format!(" {value}"), style), guidance, keys)
}

pub(super) fn render(f: &mut Frame<'_>, a: &App, t: Theme, area: Rect) {
    let s = &a.sweep;
    let w = area.width as usize;
    let layout = footer::layout(area);
    let mut body = super::body_rect(area);
    let line = |value: &str, style| Line::styled(format!(" {}", text::fit(value, w - 1)), style);
    if matches!(s.page, Page::Preparing | Page::Running) {
        let mut rows = vec![
            if s.page == Page::Preparing {
                line(" Sweep · reviewing snapshot ", t.cursor())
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
            Paragraph::new(line(
                if s.page == Page::Preparing {
                    "Snapshot only · nothing deleted."
                } else {
                    "A running call can still finish."
                },
                t.warn(),
            )),
            layout.status,
        );
        f.render_widget(Paragraph::new(footer::line(t, &[keys], w)), layout.keys);
        return;
    }

    let paged = s.paged();
    let len = s.page_len();
    let top = if paged { s.report_top.item } else { s.scroll };
    let current = top.saturating_add(1).min(len);
    // Skipped groups stay visible with the position, even when the
    // position itself has to move to the heading.
    let skipped = match s.page {
        Page::Blocked | Page::Confirm => s.skipped_count(),
        _ => 0,
    };
    let suffix = if skipped > 0 {
        format!(" · {skipped} skipped")
    } else {
        String::new()
    };
    let wide = format!("{current} / {len}{suffix}");
    let compact = format!("{current}/{len}");
    let mut guidance = None;
    let (title, subtitle, status, keys) = match s.page {
        Page::Confirm => {
            let Some(p) = &s.preview else { return };
            let (summary, _) = confirmation_counts(p, w - 1);
            (
                line("PERMANENT DELETION · NO UNDO", t.error()),
                line(
                    &summary,
                    if p.warnings.is_empty() && p.pipes == 0 {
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
            let (status, note, keys) = report_status(a, t, w.saturating_sub(compact.len() + 1));
            guidance = Some(note);
            let style = match r.outcome {
                Outcome::Completed => t.bold(),
                Outcome::Cancelled => t.warn(),
                _ => t.error(),
            };
            (
                line("Sweep report", t.cursor()),
                line(r.outcome.label(), style),
                status,
                keys,
            )
        }
        Page::Blocked => {
            let mut keys = vec![scroll()];
            if s.can_reduce() {
                keys.push(hint("s Review remaining").compact("s review").essential());
            }
            keys.extend([
                hint("4 Selection").compact("4 marks"),
                hint("r rescan").compact("r scan"),
                hint("Enter/Esc return")
                    .compact("Enter/Esc back")
                    .essential(),
            ]);
            (
                line("Nothing deleted · Sweep blocked", t.error()),
                line(&s.blocked_counts, t.bold()),
                line("Marks retained", t.mark()),
                keys,
            )
        }
        _ => return,
    };
    // Reserve the larger button footprint in both focus states. If even
    // compact digits would obscure the controls, use the fixed header.
    let used = if s.page == Page::Confirm {
        buttons(t, true).width()
    } else {
        status.width()
    };
    let fits = |right: &str| used + text::width(right) < w;
    let (title, status) = if fits(&wide) {
        (title, footer::right(status, wide, w, t))
    } else if fits(&format!("{compact}{suffix}")) {
        (
            title,
            footer::right(status, format!("{compact}{suffix}"), w, t),
        )
    } else {
        let heading = if title.width() + compact.len() < w || s.page != Page::Confirm {
            title
        } else {
            // The confirm heading is longer than either of the others.
            line("DELETE · NO UNDO", t.error())
        };
        let count = format!("{skipped} skipped");
        let status = if skipped > 0 && fits(&count) {
            footer::right(status, count, w, t)
        } else {
            status
        };
        (footer::right(heading, compact, w, t), status)
    };
    f.render_widget(Paragraph::new(vec![title, subtitle]), layout.content);
    if s.page == Page::Confirm {
        // Keep all deletion warnings in view at every scroll position.
        let lines: Vec<_> = caution(area.width, s).map(|v| line(v, t.warn())).collect();
        let height = lines.len() as u16;

        f.render_widget(Paragraph::new(lines), body);
        body.y += height;
        body.height = body.height.saturating_sub(height);
    }
    let style = if s.page == Page::Blocked {
        t.warn()
    } else {
        t.plain()
    };
    let mut rows = if paged {
        s.report_rows((area.width, area.height))
            .into_iter()
            .map(|part| line(&part, style))
            .collect::<Vec<_>>()
    } else {
        s.lines
            .iter()
            .skip(top)
            .take(body.height as usize)
            .map(|part| line(part, style))
            .collect()
    };
    if let Some(note) = guidance {
        rows.resize(usize::from(body.height).saturating_sub(1), Line::default());
        rows.push(line(note, t.plain()));
    }
    f.render_widget(Paragraph::new(rows), body);
    f.render_widget(Paragraph::new(status), layout.status);
    f.render_widget(Paragraph::new(footer::line(t, &keys, w)), layout.keys);
}
