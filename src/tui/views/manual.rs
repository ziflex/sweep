//! Manual confirmation and report. Only visible rows need path formatting.
use super::{App, Frame, Line, Paragraph, Rect, Span, Theme, details, text};
use crate::report::format_bytes;
use crate::tui::sweep::{Page, Preview, Sweep};

pub(in crate::tui) fn sweep_lines(s: &Sweep, size: (u16, u16)) -> Vec<String> {
    let w = usize::from(size.0.saturating_sub(2)).max(1);
    let wrap = |value: &str| details::wrap(value, w);
    match s.page {
        Page::Blocked => wrap(&s.message),
        Page::Report => {
            let Some(r) = &s.record else { return vec![] };
            let mut lines = wrap(&r.counts);
            if !r.detail.is_empty() {
                lines.extend(wrap(&r.detail));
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
                t.cursor(),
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
            rows.push(line(
                if s.cancelling {
                    "Cancellation requested · waiting"
                } else {
                    "x / Esc / Ctrl+C / q · cancel"
                },
                t.bold(),
            ));
        }
        Page::Blocked | Page::Confirm | Page::Report => {
            let header = &s.lines;
            let len = header.len()
                + if s.page == Page::Report {
                    s.record.as_ref().map_or(0, |r| r.len())
                } else {
                    0
                };
            let refresh;
            let (title, subtitle, action, hint) =
                if let Some(p) = s.preview.as_ref().filter(|_| s.page == Page::Confirm) {
                    let buttons = if s.delete {
                        " Cancel    [ Delete permanently ]"
                    } else {
                        "[ Cancel ]    Delete permanently"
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
                        "← → choose · Enter · Esc cancel",
                    )
                } else if let Some(r) = s.record.as_ref().filter(|_| s.page == Page::Report) {
                    refresh = if s.refreshing {
                        format!(
                            "Refreshing · {} · {:.0}s",
                            a.phase.label(),
                            a.elapsed().as_secs_f64()
                        )
                    } else {
                        s.refresh.clone().unwrap_or_default()
                    };
                    let hint = if s.refreshing {
                        "x stop · Ctrl+C twice or q quits"
                    } else if a.data.is_none() && a.scanner_lost {
                        "Restart Sweep · q quit"
                    } else if a.data.is_none() {
                        "r retry refresh · q quit"
                    } else {
                        "Enter / Esc return · q quit"
                    };
                    ("Sweep report", r.outcome.into(), refresh.as_str(), hint)
                } else {
                    (
                        "Sweep blocked",
                        "No deletion requested".into(),
                        "Review the selection before retrying",
                        "Esc / Enter return",
                    )
                };
            rows.push(line(
                title,
                if s.page == Page::Report {
                    t.cursor()
                } else {
                    t.error()
                },
            ));
            rows.push(line(&subtitle, t.bold()));
            let limit = h - 3;
            for i in s.scroll..len {
                if rows.len() >= limit {
                    break;
                }
                if let Some(v) = header.get(i) {
                    rows.push(line(v, t.plain()));
                    continue;
                }
                let n = i - header.len();
                let value = s.record.as_ref().and_then(|r| r.entry(n));
                if let Some(v) = value {
                    for part in details::wrap(&v, w - 2) {
                        if rows.len() == limit {
                            break;
                        }
                        rows.push(line(&part, t.plain()));
                    }
                }
            }
            rows.resize(limit, Line::default());
            rows.push(line(
                &format!("↑↓ scroll · {} / {}", (s.scroll + 1).min(len), len),
                t.dim(),
            ));
            let style = if s.page == Page::Confirm && s.delete {
                t.error()
            } else {
                t.mark()
            };
            rows.push(line(action, style));
            rows.push(line(hint, t.bold()));
        }
    }
    f.render_widget(Paragraph::new(rows), area);
}
