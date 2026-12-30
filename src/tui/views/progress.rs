//! The scan screen (before a first result exists) and the one-line rescan
//! summary. Shows only what the scanner reports: no percentage, because the
//! total amount of work is unknown until the scan ends.

use super::{Hint, Theme, hint};
use crate::report::{format_bytes, format_ucount};
use crate::tui::app::{App, Phase};
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::os::unix::ffi::OsStrExt;

fn secs(d: std::time::Duration) -> String {
    format!("{:.0}s", d.as_secs_f64())
}

fn coverage(t: Theme, w: usize, count: u64) -> Line<'static> {
    let value = match count {
        0 => "No read issues so far".to_string(),
        1 => "1 unreadable entry".to_string(),
        n => format!("{} unreadable entries", format_ucount(n)),
    };
    let extra = " · Some totals may be incomplete";
    let value = if count > 0 && 15 + text::width(&value) + text::width(extra) <= w {
        format!("{value}{extra}")
    } else if 10 + text::width(&value) > w {
        format!("{count} unreadable")
    } else {
        value
    };
    let label = if 15 + text::width(&value) <= w {
        "   Coverage    "
    } else if 10 + text::width(&value) <= w {
        " Coverage "
    } else {
        "Coverage "
    };
    Line::from(vec![
        Span::styled(label, t.dim()),
        Span::styled(value, if count == 0 { t.plain() } else { t.warn() }),
    ])
}

/// One-line summary of the running scan.
pub(super) fn summary(app: &App) -> String {
    let base = format!("{} · {}", app.phase.label(), secs(app.elapsed()));
    match &app.progress {
        None => base,
        Some(p) => {
            if let Some(s) = p.stalled.first() {
                return format!(
                    "{base} · waiting {:.0}s on {}",
                    s.waiting.as_secs_f64(),
                    text::display_path(s.path.as_os_str().as_bytes(), &app.home)
                );
            }
            format!(
                "{base} · {} entries · {} · {}",
                format_ucount(p.entries),
                format_bytes(p.allocated),
                p.current
                    .as_deref()
                    .map(|c| text::display_path(c.as_os_str().as_bytes(), &app.home))
                    .unwrap_or_default()
            )
        }
    }
}

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let w = body.width as usize;
    let title = match &app.phase {
        Phase::Failed(_) => " Scan failed".to_string(),
        _ => match &app.request.scope {
            crate::tui::driver::Scope::Defaults => match app.discovered {
                Some(n) => format!(" Scanning the default targets ({n} locations)"),
                None => " Discovering the default targets".to_string(),
            },
            crate::tui::driver::Scope::Home(_) => " Scanning Home".to_string(),
            crate::tui::driver::Scope::Applications(_) => " Scanning applications".to_string(),
            crate::tui::driver::Scope::Paths(p) => format!(
                " Scanning {}",
                p.iter()
                    .map(|p| text::display_path(p.as_os_str().as_bytes(), &app.home))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&title, w).into_owned(),
            if matches!(app.phase, Phase::Failed(_)) {
                t.error()
            } else {
                t.bold()
            },
        )),
        context,
    );
    let mut lines: Vec<Line<'static>> = Vec::new();
    let kv = |k: &str, v: String| -> Line<'static> {
        Line::from(vec![
            Span::styled(format!("   {k:<12}"), t.dim()),
            Span::raw(text::fit(&v, w.saturating_sub(16)).into_owned()),
        ])
    };
    let compact = body.height < 10;
    if !compact {
        lines.push(Line::default());
    }
    if let Phase::Failed(m) = &app.phase {
        lines.push(Line::from(Span::styled(
            text::fit(&format!("   {m}"), w).into_owned(),
            t.error(),
        )));
        f.render_widget(Paragraph::new(lines), body);
        return;
    }
    if compact {
        lines.push(kv(
            "Phase",
            format!("{} · {}", app.phase.label(), secs(app.elapsed())),
        ));
    } else {
        lines.push(kv("Phase", app.phase.label().to_string()));
        lines.push(kv("Elapsed", secs(app.elapsed())));
    }
    if let Some(p) = &app.progress {
        lines.push(kv("Entries", format_ucount(p.entries)));
        if body.height > 6 {
            lines.push(kv(
                "Directories",
                format!("{} read", format_ucount(p.dirs_read)),
            ));
        }
        let mut allocated = format!("{} seen so far", format_bytes(p.allocated));
        let extra = " (hard links counted per path)";
        if 16 + text::width(&allocated) + text::width(extra) <= w {
            allocated.push_str(extra);
        }
        lines.push(kv("Allocated", allocated));
        lines.push(kv(
            "Reads",
            format!(
                "{} in flight · {} queued",
                format_ucount(p.in_flight as u64),
                format_ucount(p.queued as u64)
            ),
        ));
        lines.push(coverage(t, w, p.errors));
        if let Some(c) = &p.current
            && (p.stalled.is_empty() || lines.len() + 1 < usize::from(body.height))
        {
            lines.push(kv(
                "Current",
                text::fit_left(
                    &text::display_path(c.as_os_str().as_bytes(), &app.home),
                    w.saturating_sub(16),
                )
                .into_owned(),
            ));
        }
        for s in p.stalled.iter().take(3) {
            lines.push(Line::from(Span::styled(
                text::fit(
                    &format!(
                        "   Waiting {:.0}s on {}",
                        s.waiting.as_secs_f64(),
                        text::display_path(s.path.as_os_str().as_bytes(), &app.home)
                    ),
                    w,
                )
                .into_owned(),
                t.dim(),
            )));
        }
    }
    f.render_widget(Paragraph::new(lines), body);
}

/// Keep the resting pose while a slow read is listed. Waiting rows and
/// the current path are below the broom and need the full terminal width.
pub(super) fn broom_frame(app: &App) -> Option<bool> {
    if !matches!(
        app.phase,
        Phase::Scanning(crate::scanner::Phase::Resolving | crate::scanner::Phase::Traversing)
    ) {
        return None;
    }

    // Frequent progress snapshots can preempt the tick. Use the same
    // session clock on every draw, without scheduling extra redraws.
    let waiting = app.progress.as_ref().is_some_and(|p| !p.stalled.is_empty());
    let frame = app.elapsed().as_millis() / (2 * crate::tui::TICK.as_millis());

    Some(!waiting && frame % 2 == 1)
}

pub(super) fn hints(app: &App) -> Vec<Hint> {
    let mut keys = Vec::new();
    match app.phase {
        Phase::Failed(_) if !app.scanner_lost => keys.push(hint("r scan again")),
        Phase::Discovering => keys.push(hint("Ctrl+C stop discovery")),
        Phase::Scanning(crate::scanner::Phase::Resolving | crate::scanner::Phase::Traversing) => {
            keys.push(hint("Ctrl+C stop and browse partial result").compact("Ctrl+C stop scan"))
        }
        Phase::Scanning(crate::scanner::Phase::Complete)
            if app.platform == crate::platform::Platform::Darwin =>
        {
            keys.push(hint("Ctrl+C skip optional checks").compact("Ctrl+C browse"))
        }
        Phase::Cancelling => keys.push(hint("Ctrl+C quit now")),
        _ => {}
    }
    keys.push(hint("q quit").essential());
    keys
}

pub(super) fn rescan_keys(app: &App, keys: &mut Vec<Hint>) {
    if app.phase.scanning() {
        keys.push(
            if app.phase == Phase::Cancelling {
                hint("Ctrl+C quit now").compact("Ctrl+C quit")
            } else {
                hint("Ctrl+C cancel rescan").compact("Ctrl+C stop")
            }
            .essential(),
        );
    }
}
