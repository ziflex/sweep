//! Manual confirmation and report. Only visible rows need path formatting.
use super::{App, Frame, Line, Paragraph, Rect, Span, Theme, details, text};
use crate::report::format_bytes;
use crate::tui::sweep::{Outcome, Page, Preview, ReportState, Sweep};

pub(in crate::tui) fn sweep_lines(s: &Sweep, size: (u16, u16)) -> Vec<String> {
    match s.page {
        Page::Blocked => s.blocked.clone(),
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
    let wrap = |value: &str| details::wrap(value, usize::from(width.saturating_sub(2)).max(1));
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

pub(super) fn render(f: &mut Frame<'_>, a: &App, t: Theme, area: Rect) {
    let s = &a.sweep;
    let w = area.width as usize;
    let h = area.height as usize;
    let mut rows = Vec::with_capacity(h);
    let line = |value: &str, style| {
        Line::from(Span::styled(format!(" {}", text::fit(value, w - 1)), style))
    };
    match s.page {
        Page::Closed => return,
        Page::Preparing | Page::Running => {
            rows.push(line(
                if s.page == Page::Preparing {
                    " Sweep · checking selection "
                } else {
                    " Sweep · permanent deletion "
                },
                if t.retro() && s.page == Page::Running {
                    t.cursor().patch(t.row(true).error)
                } else {
                    t.cursor()
                },
            ));
            rows.push(line(&s.progress, t.bold()));
            rows.extend(
                details::wrap(&s.counts, w - 2)
                    .iter()
                    .map(|x| line(x, t.mark())),
            );
            rows.extend(
                details::wrap(&s.current, w - 2)
                    .iter()
                    .map(|x| line(x, t.plain())),
            );
            rows.truncate(h - 2);
            rows.resize(h - 2, Line::default());
            rows.push(line("A running call can still finish.", t.warn()));
            rows.push(super::hints_line(
                t,
                if s.cancelling {
                    " Cancellation requested · |Ctrl+C| quits"
                } else {
                    " |x| / |Esc| / |q| / |n| / |Ctrl+C| · cancel"
                },
                w,
                t.bold(),
                None,
            ));
        }
        Page::Report => {
            let Some(record) = &s.record else { return };
            let count = s.lines.len() + record.len();
            let position = format!("{} / {count}", (s.report_top.item + 1).min(count));
            let mut title = format!("Sweep report · ↑↓ scroll · {position}");
            if text::width(&title) >= w {
                title = format!("Sweep report · {position}");
            }
            rows.push(line(&title, t.cursor()));
            // In retro themes only a complete removal escapes warning colors.
            let style = match record.outcome {
                Outcome::Completed => t.bold(),
                _ if !t.retro() => t.bold(),
                Outcome::Cancelled => t.warn(),
                _ => t.error(),
            };
            rows.push(line(record.outcome.label(), style));
            rows.extend(
                s.report_rows((area.width, area.height))
                    .into_iter()
                    .map(|part| line(&part, t.plain())),
            );
            rows.resize(h - 3, Line::default());

            let (status, style, guidance, hint) = match a.report_state() {
                ReportState::Refreshing => {
                    let phase = match a.phase {
                        super::Phase::Discovering => "discovering",
                        super::Phase::Scanning(crate::scanner::Phase::Resolving) => "resolving",
                        _ => a.phase.label(),
                    };
                    (
                        format!("Refreshing · {phase} · {:.0}s", a.elapsed().as_secs_f64()),
                        t.dim(),
                        "Overview available after refresh",
                        " |x| Stop refresh · |q| Quit · |Ctrl+C| twice",
                    )
                }
                ReportState::Stopping => (
                    format!("Stopping refresh · {:.0}s", a.elapsed().as_secs_f64()),
                    t.warn(),
                    "Browsing unavailable",
                    " |q| or |Ctrl+C| Quit",
                ),
                ReportState::Ready => {
                    let (status, style, guidance) = if a.data.as_ref().is_some_and(|d| d.complete())
                    {
                        (
                            "Measurements refreshed",
                            t.plain(),
                            "In Explorer, press Space to select",
                        )
                    } else {
                        (
                            "Refreshed · incomplete measurements",
                            t.warn(),
                            "≥ marks lower bounds",
                        )
                    };
                    (
                        status.into(),
                        style,
                        guidance,
                        " |1| Overview · |Enter/Esc| back · |q| quit",
                    )
                }
                ReportState::Retry => (
                    match &a.phase {
                        super::Phase::Failed(reason) => reason.clone(),
                        _ => "Refresh failed".into(),
                    },
                    t.error(),
                    "Browsing unavailable",
                    " |r| Retry refresh · |q| Quit",
                ),
                ReportState::ScannerStopped => (
                    "Scanner stopped".into(),
                    t.error(),
                    "Browsing unavailable",
                    " Restart Sweep · |q| Quit",
                ),
            };
            rows.push(line(&status, if t.retro() { style } else { t.mark() }));
            rows.push(line(guidance, t.plain()));
            rows.push(super::hints_line(t, hint, w, t.bold(), None));
        }
        Page::Blocked | Page::Confirm => {
            let header = &s.lines;
            let len = s.page_len();
            let (title, subtitle, action, hint) =
                if let Some(p) = s.preview.as_ref().filter(|_| s.page == Page::Confirm) {
                    let (cancel, delete) = if s.delete {
                        ("Cancel", "[ Delete ]")
                    } else {
                        ("[ Cancel ]", "Delete")
                    };
                    let buttons = if t.retro() {
                        Line::from(vec![
                            Span::raw(" "),
                            Span::styled(cancel, if s.delete { t.plain() } else { t.cursor() }),
                            Span::raw("    "),
                            Span::styled(
                                delete,
                                if s.delete {
                                    t.cursor().patch(t.row(true).error)
                                } else {
                                    t.error()
                                },
                            ),
                        ])
                    } else {
                        line(
                            &format!("{cancel}    {delete}"),
                            if s.delete { t.error() } else { t.mark() },
                        )
                    };
                    (
                        "PERMANENT DELETION · NO UNDO",
                        format!(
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
                            }
                        ),
                        buttons,
                        " |← →| choose · |Enter| · |Esc| cancel",
                    )
                } else {
                    (
                        "Nothing deleted · Sweep blocked",
                        s.blocked_counts.clone(),
                        super::hints_line(
                            t,
                            if s.can_reduce() {
                                " |s| Review remaining · |4| Selection"
                            } else {
                                " |4| Selection"
                            },
                            w,
                            t.mark(),
                            None,
                        ),
                        " |r| rescan · |Esc| / |Enter| return",
                    )
                };
            rows.push(line(title, t.error()));
            let subtitle_style = if t.retro()
                && s.page == Page::Confirm
                && s.preview.as_ref().is_some_and(|p| !p.warnings.is_empty())
            {
                t.bold().patch(t.warn())
            } else {
                t.bold()
            };
            rows.push(line(&subtitle, subtitle_style));
            let limit = h - 3;
            let position = if s.paged() {
                rows.extend(
                    s.report_rows((area.width, area.height))
                        .into_iter()
                        .map(|part| {
                            line(
                                &part,
                                if t.retro() && s.page == Page::Blocked {
                                    t.warn()
                                } else {
                                    t.plain()
                                },
                            )
                        }),
                );
                s.report_top.item
            } else {
                rows.extend(
                    header
                        .iter()
                        .skip(s.scroll)
                        .take(limit - 2)
                        .map(|v| line(v, t.plain())),
                );
                s.scroll
            };
            rows.resize(limit, Line::default());
            let mut hint_scroll = format!(" |↑↓| scroll · {} / {}", (position + 1).min(len), len);
            let skipped = s.skipped_count();
            if skipped > 0 {
                hint_scroll.push_str(&format!(" · {skipped} skipped"));
                // Keep the exclusion count visible even with large row
                // numbers. The two emphasis delimiters take no cells.
                if hint_scroll.chars().count() > w + 2 {
                    hint_scroll = format!(" |↑↓| scroll · {skipped} skipped");
                }
            }
            rows.push(super::hints_line(t, &hint_scroll, w, t.dim(), None));
            rows.push(action);
            let danger = (s.page == Page::Confirm && s.delete).then_some("Enter");
            rows.push(super::hints_line(t, hint, w, t.bold(), danger));
        }
    }
    f.render_widget(Paragraph::new(rows), area);
}
