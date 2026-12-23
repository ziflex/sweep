//! Scan diagnostics occupy the ordinary content area. Only visible records
//! are formatted. Full paths have a separate, vertically scrollable view.

use super::{Hint, Theme, footer, hint, text};
use crate::platform::Platform;
use crate::storage::{IssueOp, RootStatus};
use crate::tui::app::{App, Loaded, Phase};
use crate::tui::diagnostics::{Cause, Groups, Index, Page, Record, Source};
use crate::tui::sweep::ReportState;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::os::unix::ffi::OsStrExt;

fn preview((w, h): (u16, u16)) -> bool {
    w >= 70 && h >= 16
}

pub(in crate::tui) fn height(size: (u16, u16), page: Page) -> usize {
    // Header and context, then two footer rows. Causes also explains
    // coverage and separates the three counts from skipped work.
    let extra = match page {
        Page::Causes => 4,
        Page::Issues if preview(size) => 6,
        _ => 0,
    };
    usize::from(size.1.saturating_sub(4 + extra)).max(1)
}

fn explanation(r: &Record, platform: Platform) -> &'static str {
    if r.parent_only() {
        return "A child disappeared before its metadata was read. Only the containing folder was recorded.";
    }
    match r.cause() {
        Cause::Permission => "Access was denied to this entry or a folder on the way to it.",
        // EPERM: macOS privacy controls (TCC) are a common source; on
        // Linux it is a security module, an inode attribute or a sandbox.
        Cause::Privacy => match platform {
            Platform::Darwin => {
                "Privacy controls, a sandbox or another system rule may apply. The error cannot tell us which."
            }
            Platform::Linux => {
                "A security module, a sandbox or another system rule may apply. The error cannot tell us which."
            }
        },
        Cause::Changed if r.issue.warning => "This folder was already visited under another name.",
        Cause::Changed => "The entry changed or disappeared during the scan.",
        Cause::Missing => "Sweep could not find the requested location.",
        Cause::Symlink => "Sweep recorded the link itself and did not follow its target.",
        Cause::Automount => {
            "Sweep never triggers a mount, so this folder was not opened. Mount it, then scan its path."
        }
        Cause::Other => "An unexpected read failure prevented measurement.",
        Cause::Internal => "Sweep encountered an internal error while reading this location.",
    }
}

fn impact(r: &Record) -> &'static str {
    if r.issue.warning {
        return "This warning leaves coverage unchanged.";
    }
    match r.issue.op {
        IssueOp::Resolve => "This requested root was not measured. Scan totals are lower bounds.",
        IssueOp::Lstat => "The size is unknown. Totals above this entry are lower bounds.",
        IssueOp::Readdir => {
            "Part or all of this subtree may be missing. Its totals are lower bounds."
        }
    }
}

pub(in crate::tui) fn details(app: &App) -> Vec<String> {
    let Some(data) = app.data.as_ref() else {
        return Vec::new();
    };
    let width = usize::from(app.size.0.saturating_sub(2));

    if app.diagnostics.page == Page::Fallbacks {
        let mut lines = Vec::new();

        for gap in data.fallbacks() {
            let row = format!("{} · {}", gap.id, gap.reason.as_str());
            lines.extend(super::details::wrap(&row, width));
        }

        return lines;
    }

    let Some(r) = app.diagnostics.selected(data) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let mut add = |s: &str| lines.extend(super::details::wrap(s, width));
    add(impact(r));
    add(explanation(r, app.platform));
    match r.source {
        Source::Root(_) => add("No scanned entry is available to open."),
        Source::Node(_) if r.parent_only() => add("Enter shows the recorded folder."),
        Source::Node(id)
            if data.result.node(id).parent().is_none() && !data.result.node(id).is_dir() =>
        {
            add("Enter shows the root in Overview.")
        }
        _ => {}
    }
    let issue = r.issue;
    let op = match issue.op {
        IssueOp::Resolve => "Resolve root",
        IssueOp::Lstat => "Read metadata",
        IssueOp::Readdir => "Read folder",
    };
    add(&format!("{op} ({})", issue.op.as_str()));
    add(&format!("Reason · {}", issue.message()));
    add(&format!("Path · {}", text::display(&r.path)));
    lines
}

fn heading(app: &App, t: Theme, w: usize) -> Line<'static> {
    let title = " Diagnostics ";
    let room = w.saturating_sub(title.len() + 1);
    let status = if app.provisional() {
        super::refresh_status(app, room)
    } else {
        super::rescan_status(app).unwrap_or_default()
    };
    footer::right(
        Line::from(Span::styled(title, t.badge())),
        text::fit(&status, room).into_owned(),
        w,
        t,
    )
}

fn summary(
    data: &Loaded,
    root: Option<usize>,
    index: &Index,
    groups: &Groups,
    t: Theme,
    w: usize,
) -> Vec<Line<'static>> {
    // Completeness describes the whole scan. Counts and skipped work
    // follow the requested root, including a root with no arena node.
    let (stats, unvisited_roots) = match root.and_then(|i| data.result.roots().get(i)) {
        Some(r) => (
            r.node
                .map(|id| data.projection.stats(&data.result.node(id)))
                .unwrap_or_default(),
            usize::from(r.status == RootStatus::NotScanned),
        ),
        None => (*data.projection.totals(&data.result), index.unvisited_roots),
    };
    let interrupted = data.result.info().interrupted;
    let complete = data.complete();
    let status = if interrupted {
        "Interrupted"
    } else if !complete {
        "Incomplete"
    } else if index.all.warnings > 0 {
        "Complete · warnings only"
    } else if data.projection.active() {
        "Complete"
    } else {
        "Complete for the scanned scope"
    };
    let prior = if data.projection.active() {
        "Prior scan · "
    } else if root.is_some() {
        "Scan · "
    } else {
        ""
    };
    let (folder, file) = if complete {
        (
            "No read failures in the scanned scope.",
            "Warnings leave coverage intact.",
        )
    } else if w >= 60 {
        (
            "One unreadable folder can hide an entire subtree.",
            "A missing file size is unknown. 0 B is a measurement.",
        )
    } else {
        (
            "Unreadable folders may hide subtrees.",
            "Unknown file size ≠ a measured 0 B.",
        )
    };
    let meaning = if complete {
        ""
    } else if w >= 60 {
        " · ≥ means at least the amount shown"
    } else if data.projection.active() {
        " · ≥ at least"
    } else {
        " · ≥ means at least"
    };
    let noun = if groups.unreadable == 1 {
        "entry"
    } else {
        "entries"
    };
    let plural = |n| if n == 1 { "" } else { "s" };
    let mut counts = format!(
        "{} unreadable {noun} · {} root issue{}",
        groups.unreadable,
        groups.roots,
        plural(groups.roots)
    );
    if text::width(&counts) >= w {
        counts = format!(
            "{} unreadable · {} root issue{}",
            groups.unreadable,
            groups.roots,
            plural(groups.roots)
        );
        if text::width(&counts) >= w {
            counts = format!("Unreadable {} · Roots {}", groups.unreadable, groups.roots);
        }
    }
    let warnings = format!("{} warning{}", groups.warnings, plural(groups.warnings));
    let mut skipped = Vec::new();
    let clean = complete && index.all.all.is_empty();
    if clean {
        let n = data.rows.len();
        counts = format!("{n} requested location{} in scope", plural(n));
    } else if text::width(&counts) + text::width(&warnings) + 4 <= w {
        counts.push_str(&format!(" · {warnings}"));
    } else {
        skipped.push(warnings);
    }
    if stats.skipped > 0 {
        skipped.push(format!("{} skipped", stats.skipped));
    }
    // Pack three groups into at most three rows. Borrow explanation
    // rows as needed so the cause list keeps its full navigation area.
    let mut skipped = skipped.join(" · ");
    if text::width(&skipped) >= w {
        skipped = format!("{} warn · {} skipped", groups.warnings, stats.skipped);
    }
    let mut secondary = vec![skipped];
    let mut add = |group: String| {
        if let Some(row) = secondary.last_mut() {
            let sep = if row.is_empty() { "" } else { " · " };
            if text::width(row) + text::width(sep) + text::width(&group) < w {
                row.push_str(sep);
                row.push_str(&group);
                return;
            }
        }
        secondary.push(group);
    };
    let unvisited = stats.not_scanned;
    if unvisited_roots > 0 {
        let roots = format!(
            "{unvisited_roots} unvisited root{}",
            plural(unvisited_roots)
        );
        let both = format!("{unvisited} unvisited · {roots}");
        add(if unvisited == 0 {
            roots
        } else if text::width(&both) < w {
            both
        } else {
            format!(
                "Unvisited {unvisited} · {unvisited_roots} root{}",
                plural(unvisited_roots)
            )
        });
    } else if unvisited > 0 {
        add(format!("{unvisited} unvisited"));
    }
    if root.is_none() && !data.not_present.is_empty() {
        let n = data.not_present.len();
        add(format!("{n} optional root{} absent", plural(n)));
    }
    let line = |s: &str, style| Line::styled(text::fit(&format!(" {s}"), w).into_owned(), style);
    let mut lines = vec![line(
        &format!("{prior}{status}{meaning}"),
        if complete { t.mark() } else { t.warn() },
    )];
    if !clean {
        if secondary.len() == 1 {
            lines.extend([line(folder, t.plain()), line(file, t.plain())]);
        } else if secondary.len() == 2 {
            lines.push(line("Unknown size ≠ a measured 0 B.", t.plain()));
        }
    }
    lines.push(line(&counts, t.bold()));
    lines.extend(secondary.iter().map(|row| line(row, t.dim())));
    lines
}

fn root_name(data: &Loaded, root: Option<usize>) -> String {
    match root.and_then(|i| data.result.roots().get(i)) {
        None => "All roots".into(),
        Some(r) => text::display(r.requested.as_os_str().as_bytes()),
    }
}

fn issue_line(r: &Record, w: usize, focused: bool, t: Theme) -> Line<'static> {
    let styles = t.row(focused);
    let label = if r.issue.warning {
        "Warning"
    } else if matches!(r.source, Source::Root(_)) {
        "Root issue"
    } else {
        "Unreadable"
    };
    let style = match r.cause() {
        Cause::Internal | Cause::Other => styles.error,
        _ if r.issue.warning => styles.secondary,
        _ => styles.warning,
    };
    let label = format!(" {label:<10} ");
    let mut line = if w >= 70 {
        Line::from(vec![
            Span::styled(label, styles.secondary),
            Span::styled(format!("{:<23} ", r.cause().label()), style),
        ])
    } else {
        Line::from(Span::styled(label, style))
    };
    line.push_span(Span::styled(
        format!("{:<7} ", r.issue.op.as_str()),
        styles.secondary,
    ));
    let path = text::display(&r.path);
    line.push_span(text::fit_left(&path, w.saturating_sub(line.width())).into_owned());
    styles.finish(line, w)
}

fn content(app: &App, t: Theme, w: usize) -> (Vec<Line<'static>>, String, String) {
    let mut lines = vec![heading(app, t, w)];
    let state = &app.diagnostics;
    let Some(data) = app.data.as_ref() else {
        return (lines, String::new(), String::new());
    };
    let Some((index, groups)) = state.current(data) else {
        let (message, style) = if let Some(error) = &state.error {
            (
                format!(
                    "Could not prepare Diagnostics · {}",
                    text::display(error.as_bytes())
                ),
                t.error(),
            )
        } else if app.queries_lost {
            (
                "Background queries stopped. Restart Sweep to inspect issues.".into(),
                t.error(),
            )
        } else if app.provisional() {
            ("Preparing prior scan issues…".into(), t.dim())
        } else {
            ("Preparing recorded issues…".into(), t.dim())
        };
        for part in super::details::wrap(&message, w - 2) {
            lines.push(Line::styled(format!(" {part}"), style));
        }
        return (lines, String::new(), String::new());
    };
    let root = root_name(data, state.root);
    let (cause, rows) = groups.group(state.causes.index);
    let height = height(app.size, state.page);
    let context = |label: &str| {
        let prior = if app.provisional() {
            "Prior scan · "
        } else {
            ""
        };
        Line::styled(
            text::fit(&format!(" {prior}{label}"), w).into_owned(),
            t.bold(),
        )
    };
    let (cursor, len) = match state.page {
        Page::Causes => {
            lines.extend(summary(data, state.root, index, groups, t, w));
            if groups.all.is_empty() {
                let empty = if state.root.is_some() {
                    " No issues recorded for this root."
                } else {
                    " No read issues or warnings recorded."
                };
                lines.push(Line::styled(empty, t.dim()));
                return (lines, root, String::new());
            }
            (state.causes, groups.causes.len() + 1)
        }
        Page::Roots => {
            lines.push(context("Requested roots · counts can overlap"));
            (state.roots, data.rows.len() + 1)
        }
        Page::Issues => {
            let label = cause.map_or("All issues", Cause::label);
            if w < 70
                && cause.is_none()
                && let Some(r) = state.selected(data)
            {
                if app.provisional() {
                    lines.push(context(r.cause().label()));
                } else {
                    lines.push(context(&format!("{label} · {}", r.cause().label())));
                }
            } else {
                lines.push(context(label));
            }
            (state.issues, rows.len())
        }
        Page::Fallbacks | Page::Details => {
            let scope = if state.page == Page::Fallbacks {
                lines.push(context("Target fallbacks · settings not read"));
                "All discovered targets".to_owned()
            } else {
                let Some(r) = state.selected(data) else {
                    return (lines, root, String::new());
                };
                lines.push(context(r.cause().label()));
                format!("Issue {} / {}", state.issues.index + 1, rows.len())
            };

            let parts = details(app);
            let last = (state.scroll + height).min(parts.len());
            let position = format!("{}–{} / {}", state.scroll + 1, last, parts.len());
            lines.extend(
                parts
                    .into_iter()
                    .skip(state.scroll)
                    .take(height)
                    .map(|s| Line::from(format!(" {s}"))),
            );
            return (lines, scope, position);
        }
    };
    let end = (cursor.offset + height).min(len);
    for i in cursor.offset..end {
        let focused = i == cursor.index;
        let style = t.row(focused);
        let line = match state.page {
            Page::Causes => {
                let (cause, ids) = groups.group(i);
                let label = format!(
                    " {:>6}  {}",
                    ids.len(),
                    cause.map_or("All issues", Cause::label)
                );
                let line = if matches!(cause, Some(Cause::Other | Cause::Internal)) {
                    Line::from(Span::styled(label, style.error))
                } else {
                    Line::from(label)
                };
                style.finish(line, w)
            }
            Page::Roots => {
                let row = i.checked_sub(1).and_then(|n| data.rows.get(n));
                let id = row.map(|r| r.root);
                let count = index.groups(data, id).all.len();
                let status = row.map_or("", |r| r.status.as_str());
                let prefix = format!(" {count:>6}  {status:<12} ");
                let name = root_name(data, id);
                let path = text::fit_left(&name, w.saturating_sub(prefix.len()));
                style.finish(Line::from(format!("{prefix}{path}")), w)
            }
            Page::Issues => issue_line(&index.records[rows[i]], w, focused, t),
            Page::Details | Page::Fallbacks => break,
        };
        lines.push(line);
    }
    if state.page == Page::Issues
        && preview(app.size)
        && let Some(r) = state.selected(data)
    {
        // Keep the preview still as the selection moves. The full record
        // and unabridged path remain scrollable with i at every width.
        lines.resize(2 + height + 1, Line::default());
        let reason = format!("Reason · {}", r.issue.message());
        for (s, style) in [
            (impact(r), t.bold()),
            (explanation(r, app.platform), t.plain()),
            (&reason, t.dim()),
        ] {
            for part in super::details::wrap(s, w - 2) {
                lines.push(Line::styled(format!(" {part}"), style));
            }
        }
    }
    (lines, root, format!("{} / {len}", cursor.index + 1))
}

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect) -> Line<'static> {
    let w = usize::from(area.width);
    let (lines, scope, position) = content(app, t, w);
    let room = w.saturating_sub(text::width(&position) + 2);
    let status = if let Phase::Failed(reason) = &app.phase
        && app.diagnostics.root.is_some()
        && !app.diagnostics.page.scrollable()
    {
        // The header already reports an incomplete refresh. Keep the
        // filter visible even when its path needs the entire status row.
        let mut line = Line::styled(format!(" {}", text::fit_left(&scope, room)), t.dim());
        if text::width(&scope) + 3 + text::width(reason) <= room {
            line.push_span(Span::styled(format!(" · {reason}"), t.error()));
        }
        line
    } else if let Phase::Failed(reason) = &app.phase {
        Line::styled(format!(" {}", text::fit(reason, room)), t.error())
    } else if let Some(msg) = &app.message {
        Line::styled(format!(" {}", text::fit(msg, room)), t.warn())
    } else {
        Line::styled(format!(" {}", text::fit_left(&scope, room)), t.dim())
    };
    f.render_widget(Paragraph::new(lines), area);
    footer::right(status, position, w, t)
}

pub(super) fn hints(app: &App) -> Vec<Hint> {
    let mut keys = Vec::new();
    let state = &app.diagnostics;
    if let Some(data) = &app.data
        && let Some((_, groups)) = state.current(data)
    {
        let can_move = state.page != Page::Causes || !groups.all.is_empty();
        if can_move {
            keys.push(
                if state.page.scrollable() {
                    hint("↑↓ scroll")
                } else {
                    hint("↑↓ move")
                }
                .compact("↑↓"),
            );
        }
        match state.page {
            Page::Causes => {
                if !data.fallbacks().is_empty() {
                    keys.push(hint("d target fallbacks").compact("d targets").essential());
                }

                if !groups.all.is_empty() {
                    keys.push(hint("Enter list").essential());
                }
                if !data.rows.is_empty() {
                    keys.push(hint("f root").essential());
                }
            }
            Page::Roots => keys.push(hint("Enter choose").essential()),
            Page::Fallbacks => {}
            Page::Issues | Page::Details => {
                if let Some(r) = state.selected(data)
                    && matches!(r.source, Source::Node(_))
                {
                    keys.push(
                        hint(if r.parent_only() {
                            "Enter folder"
                        } else {
                            "Enter reveal"
                        })
                        .essential(),
                    );
                }
                if state.page == Page::Issues {
                    keys.push(hint("i details").compact("i info").essential());
                }
            }
        }
        if can_move {
            keys.push(hint("PgUp/PgDn page").secondary());
            keys.push(hint("Home/End").secondary());
        }
    }
    keys.push(hint("? help").compact("?"));
    match app.report_state() {
        ReportState::Refreshing => keys.push(hint("x stop").essential()),
        ReportState::Retry => keys.push(hint("r retry").essential()),
        _ if app.phase == Phase::Cancelling => keys.push(hint("Ctrl+C quit").essential()),
        _ => super::progress::rescan_keys(app, &mut keys),
    }
    keys.push(hint("Esc back").essential());
    keys
}
