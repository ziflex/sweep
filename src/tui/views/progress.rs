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
            if t.retro() && matches!(app.phase, Phase::Failed(_)) {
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
    lines.push(Line::default());
    if let Phase::Failed(m) = &app.phase {
        lines.push(Line::from(Span::styled(
            text::fit(&format!("   {m}"), w).into_owned(),
            t.error(),
        )));
        f.render_widget(Paragraph::new(lines), body);
        return;
    }
    lines.push(kv("Phase", app.phase.label().to_string()));
    lines.push(kv("Elapsed", secs(app.elapsed())));
    if let Some(p) = &app.progress {
        lines.push(kv("Entries", format_ucount(p.entries)));
        lines.push(kv(
            "Directories",
            format!("{} read", format_ucount(p.dirs_read)),
        ));
        lines.push(kv(
            "Allocated",
            format!(
                "{} seen so far (hard links counted per path)",
                format_bytes(p.allocated)
            ),
        ));
        lines.push(kv(
            "Reads",
            format!(
                "{} in flight · {} queued",
                format_ucount(p.in_flight as u64),
                format_ucount(p.queued as u64)
            ),
        ));
        let errors = kv("Errors", format_ucount(p.errors));
        lines.push(if t.retro() && p.errors > 0 {
            errors.style(t.error())
        } else {
            errors
        });
        if let Some(c) = &p.current {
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
                        "   Waiting {:.0}s on {} ({})",
                        s.waiting.as_secs_f64(),
                        text::display_path(s.path.as_os_str().as_bytes(), &app.home),
                        match app.platform {
                            crate::platform::Platform::Darwin =>
                                "a macOS privacy prompt, or a slow network/cloud volume?",
                            crate::platform::Platform::Linux =>
                                "a slow network, FUSE or removable filesystem?",
                        }
                    ),
                    w,
                )
                .into_owned(),
                t.warn(),
            )));
        }
    }
    f.render_widget(Paragraph::new(lines), body);
    // Reuse the session clock. Frequent progress snapshots can preempt
    // the timeout, so sample the same two-tick phase on existing draws.
    if matches!(
        app.phase,
        Phase::Scanning(crate::scanner::Phase::Resolving | crate::scanner::Phase::Traversing)
    ) && app.progress.as_ref().is_none_or(|p| p.stalled.is_empty())
        && app.mode == super::Mode::Normal
    {
        let frame = app.elapsed().as_millis() / (2 * crate::tui::TICK.as_millis());
        super::broom(f, t, body, frame % 2 == 1);
    }
}

pub(super) fn hints(app: &App) -> Vec<Hint> {
    let mut keys = Vec::new();
    match app.phase {
        Phase::Failed(_) if !app.scanner_lost => keys.push(hint("r scan again")),
        Phase::Discovering => keys.push(hint("Ctrl+C stop discovery")),
        Phase::Scanning(crate::scanner::Phase::Resolving | crate::scanner::Phase::Traversing) => {
            keys.push(hint("Ctrl+C stop and browse partial result").compact("Ctrl+C stop scan"))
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
