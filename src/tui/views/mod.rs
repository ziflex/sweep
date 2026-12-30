//! Rendering. Every function here takes `&App` and draws into a frame: no
//! filesystem access, no scans, no sorting, no threads. Lists render only
//! their visible rows. All entry names pass through [`super::text`].
//!
//! Screen layout (rows): header · context line · body · status · key hints.

mod applications;
mod artifacts;
pub mod details;
pub(super) mod diagnostics;
mod explorer;
mod footer;
pub(super) mod help;
mod lists;
mod manual;
pub(super) use manual::{manual_height, manual_width, preview_lines, sweep_lines};
mod overview;
mod progress;
pub mod review;
mod scope;
mod theme;
pub use theme::Theme;

use super::app::{App, Confirm, InputKind, Mode, Phase, View};
use super::filter::Form;
use super::text;
use crate::report::AgeSource;
use footer::{Hint, hint, scroll};
use ratatui::Frame;
use ratatui::layout::{Rect, Size};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// Smallest usable terminal.
pub const MIN_WIDTH: u16 = 40;
pub const MIN_HEIGHT: u16 = 10;

/// Width of the Details side panel.
pub const PANEL_WIDTH: u16 = 46;

pub(super) const BROOM_SIZE: Size = Size::new(10, 5);

struct ListLayout {
    age_row: Option<Rect>,
    main: Rect,
    panel: Option<Rect>,
}

pub(super) fn body_rect(area: Rect) -> Rect {
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        return Rect::default();
    }
    let content = footer::layout(area).content;
    Rect::new(content.x, content.y + 2, content.width, content.height - 2)
}

/// The age summary spans both the list and Details. Reserve it before
/// splitting the body so drawing and paging use the same height.
fn list_layout(app: &App, view: View, mut main: Rect) -> ListLayout {
    let age = match view {
        View::Explorer => app.filter.age,
        View::Search => app.search.age,
        _ => Default::default(),
    };

    let age_row = if (age.active() || app.needs_tree(view)) && main.height > 0 {
        let compact_tree = age.source() == AgeSource::Tree && main.width < 80 && age.active();
        let height = if compact_tree { 2 } else { 1 }.min(main.height);
        let row = Rect { height, ..main };
        main.y += height;
        main.height -= height;
        Some(row)
    } else {
        None
    };

    let show_panel = view == app.view && app.details && app.details_as_panel();

    let panel = if show_panel && app.inspected().is_some() {
        let width = PANEL_WIDTH.min(main.width / 2);
        main.width -= width;
        Some(Rect::new(main.right(), main.y, width, main.height))
    } else {
        None
    };

    ListLayout {
        age_row,
        main,
        panel,
    }
}

/// List rows for a view (also its page size).
pub fn list_rows(app: &App) -> usize {
    list_rows_for(app, app.view)
}

pub(super) fn list_rows_for(app: &App, view: View) -> usize {
    if view == View::Review {
        return review::layout_for_app(app).rows.height as usize;
    }

    let body = body_rect(Rect::new(0, 0, app.size.0, app.size.1));
    let height = usize::from(list_layout(app, view, body).main.height);

    let extra = match view {
        View::Overview => overview::HEADER_LINES + 1,
        View::Selection => lists::SELECTION_HEADER_LINES + 1,
        _ => 1,
    };

    height.saturating_sub(extra).max(1)
}

/// Draws the whole screen.
pub fn render(f: &mut Frame<'_>, app: &App) {
    render_frame(f, app, true);
}

/// Return the exact cells occupied by the fallback so the terminal owner
/// can place an image over them without guessing the layout.
pub(super) fn render_frame(f: &mut Frame<'_>, app: &App, animate: bool) -> Option<Rect> {
    let area = f.area();
    let t = app.theme;
    t.paint(f, area);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let context = match app.sweep.page {
            super::sweep::Page::Running | super::sweep::Page::Preparing if app.sweep.cancelling => {
                "Cancellation requested"
            }
            super::sweep::Page::Running | super::sweep::Page::Preparing => "Sweep in progress",
            super::sweep::Page::Closed if app.view == View::Review => "READ-ONLY REVIEW",
            _ => "",
        };
        // During Sweep `q` cancels instead of quitting, so the exit hint
        // depends on the page. It has its own line: a narrow first line
        // cannot cut it off.
        let exit = match app.sweep.page {
            super::sweep::Page::Closed
                if app.mode != Mode::Normal
                    || (app.view == View::Review
                        && (app.review.input.is_some() || app.review.clear_confirm)) =>
            {
                "Esc returns"
            }
            super::sweep::Page::Closed | super::sweep::Page::Report => "q quits",
            super::sweep::Page::Confirm | super::sweep::Page::Blocked => "Esc returns",
            super::sweep::Page::Running | super::sweep::Page::Preparing => {
                if app.sweep.cancelling {
                    "Ctrl+C quits"
                } else {
                    "Ctrl+C cancels"
                }
            }
        };
        let msg = format!("Terminal too small · need {MIN_WIDTH}×{MIN_HEIGHT}");
        let w = area.width as usize;
        let exit = if text::width(exit) <= w {
            exit
        } else {
            exit.split(' ').next().unwrap_or_default()
        };
        if area.height > 1 {
            f.render_widget(
                Paragraph::new(vec![
                    Line::styled(text::fit(&msg, w).into_owned(), t.warn()),
                    Line::from(text::fit(context, w).into_owned()),
                ]),
                Rect {
                    height: area.height - 1,
                    ..area
                },
            );
        }
        if area.height > 0 && text::width(exit) <= w {
            f.render_widget(
                Paragraph::new(Line::styled(exit, t.accent())),
                Rect::new(area.x, area.bottom() - 1, area.width, 1),
            );
        }

        return None;
    }

    if app.sweep.page != super::sweep::Page::Closed {
        manual::render(f, app, t, area);
        return None;
    }

    if let Mode::Scope(chooser) = &app.mode {
        scope::render(f, app, chooser);
        return None;
    }

    let layout = footer::layout(area);

    let (status, icon) = if app.mode == Mode::Applications {
        (applications::render(f, app, t, layout.content), None)
    } else if app.mode == Mode::Diagnostics {
        (diagnostics::render(f, app, t, layout.content), None)
    } else {
        render_browsing(f, app, t, area, layout.content, animate)
    };

    f.render_widget(Paragraph::new(status), layout.status);
    f.render_widget(
        Paragraph::new(footer::line(t, &hints(app), area.width as usize)),
        layout.keys,
    );

    icon
}

fn render_browsing(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    area: Rect,
    content: Rect,
    animate: bool,
) -> (Line<'static>, Option<Rect>) {
    let mut position = None;
    let mut icon = None;
    let w = area.width;
    let header = Rect::new(area.x, area.y, w, 1);
    let context = Rect::new(area.x, area.y + 1, w, 1);
    let body = body_rect(area);
    f.render_widget(Paragraph::new(header_line(app, t, w as usize)), header);
    if app.data.is_none() {
        progress::render(f, app, t, context, body);

        if app.mode == Mode::Normal
            && let Some(swing) = progress::broom_frame(app)
        {
            icon = broom(f, t, body, animate && swing);
        }
    } else if app.view == View::Review {
        review::render(f, app, t, context, body);
        if app.mode == Mode::Normal
            && !app.review.clear_confirm
            && app.review.input.is_none()
            && let Some(d) = review::layout_for_app(app).details
        {
            let remaining = app
                .review
                .detail_cache
                .len()
                .saturating_sub(app.review.scroll + d.inner.height as usize);
            position = Some(if d.modal || app.review.focused {
                format!("{remaining} below")
            } else {
                format!("Details · {remaining} below")
            });
        }
    } else {
        let ListLayout {
            age_row,
            main,
            panel,
        } = list_layout(app, app.view, body);

        if let Some(row) = age_row {
            age_summary(f, app, t, row);
        }

        match app.view {
            View::Overview => overview::render(f, app, t, context, main),
            View::Explorer => explorer::render(f, app, t, context, main),
            View::Files => lists::render_files(f, app, t, context, main),
            View::Search => lists::render_search(f, app, t, context, main),
            View::Selection => lists::render_selection(f, app, t, context, main),
            View::Artifacts => artifacts::render(f, app, t, context, main),
            View::Review => {}
        }

        if let (Some(p), Some(id)) = (panel, app.inspected()) {
            let counts = details::render_panel(f, app, t, p, id);
            if app.mode == Mode::Normal {
                position = if app.details_focus {
                    counts
                } else {
                    counts.map(|n| format!("Details · {n}"))
                };
            }
        }
    }
    match &app.mode {
        Mode::Help { scroll, page } => {
            let inner = page.render(f, t, content, *scroll);

            if *scroll == 0 {
                icon = broom(f, t, inner, false);
            }
        }
        Mode::Details => {
            if let Some(id) = app.inspected() {
                position = details::render_modal(f, app, t, area, id);
            }
        }
        Mode::Filter(form) => filter_form(f, app, t, content, form),
        Mode::Confirm(c) => confirm(f, t, content, c),
        Mode::Dropped { scroll } => position = dropped(f, app, t, content, *scroll),
        Mode::Normal
        | Mode::Scope(_)
        | Mode::Diagnostics
        | Mode::Applications
        | Mode::Input { .. } => {}
    }
    let width = usize::from(w);

    let status = if let Some(position) = position {
        let room = width.saturating_sub(text::width(&position) + 1);
        footer::right(status_line(app, t, room), position, width, t)
    } else {
        status_line(app, t, width)
    };

    (status, icon)
}

fn refresh_status(app: &App, room: usize) -> String {
    use super::sweep::ReportState;
    let seconds = app.elapsed().as_secs();
    let status = match app.report_state() {
        ReportState::Refreshing => {
            let label = if app.sizes_visible() {
                "Estimated sizes"
            } else {
                "Sizes hidden"
            };
            let status = format!("Refreshing · {seconds}s · {label}");
            if text::width(&status) <= room {
                status
            } else if app.sizes_visible() && room >= 28 {
                format!("Refreshing · {seconds}s · Estimated")
            } else {
                let short = if app.sizes_visible() {
                    "Est."
                } else {
                    "Sizes ?"
                };
                format!("Refreshing {seconds}s · {short}")
            }
        }
        ReportState::Stopping => "Stopping refresh".into(),
        ReportState::ScannerStopped if room >= 34 => "Refresh incomplete · Restart Sweep".into(),
        ReportState::ScannerStopped | ReportState::Retry => "Refresh incomplete".into(),
        ReportState::Ready => String::new(),
    };
    text::fit(&status, room).into_owned()
}

fn header_line(app: &App, t: Theme, w: usize) -> Line<'static> {
    let brand = if app.view == View::Review {
        " sweep READ-ONLY "
    } else {
        " sweep "
    };
    let mut spans = vec![Span::styled(brand, t.badge())];
    let right = format!(
        " {} · sort {} ",
        if app.view == View::Review {
            app.review.spec.measure.label()
        } else {
            app.measure.label()
        },
        match app.view {
            View::Files => app.files.sort.label(),
            View::Search => app.search.sort.label(),
            View::Selection => "path ↑".into(),
            View::Overview => "size ↓".into(),
            View::Artifacts => "size ↓".into(),
            View::Review => app.review.spec.sort.label().into(),
            View::Explorer => app.sort.label(),
        }
    );
    if app.provisional() {
        let title = app.view.title();
        let room = w.saturating_sub(text::width(title) + 3);
        let status = refresh_status(app, room);
        let left = if text::width(&right) + text::width(&status) <= room {
            format!(" {title}  {right}")
        } else {
            format!(" {title}")
        };
        return footer::right(Line::styled(left, t.bold()), status, w, t);
    }
    let room = w.saturating_sub(text::width(brand) + text::width(&right));

    if app.needs_tree(app.view) && room < 24 {
        let title = format!(" {}", app.view.title());
        let compact = right.replace(" · sort ", " · ");
        return footer::right(Line::styled(title, t.accent()), compact, w, t);
    }

    let full: usize = View::ALL.iter().map(|v| text::width(v.title()) + 4).sum();
    let mut used = 0;
    for (i, v) in View::ALL.iter().enumerate() {
        let label = if full <= room {
            format!(" {} {} ", i + 1, v.title())
        } else if *v == app.view {
            format!(" {} ", v.title())
        } else {
            format!(" {} ", i + 1)
        };
        let lw = text::width(&label);
        if used + lw > room {
            break;
        }
        used += lw;
        let style = if *v == app.view { t.accent() } else { t.dim() };
        spans.push(Span::styled(label, style));
    }
    spans.push(Span::raw(" ".repeat(room - used)));
    spans.push(Span::styled(right, t.dim()));
    Line::from(spans)
}

// Draw into spare cells only after wrapping and clipping. The extra
// column on the left keeps the mark clear of a wide glyph's trailing cell.
fn broom(f: &mut Frame<'_>, t: Theme, area: Rect, swing: bool) -> Option<Rect> {
    let Size { width, height } = BROOM_SIZE;

    if !t.retro() || area.width < 64 || area.height < height {
        return None;
    }

    let x = area.right() - width - 2;
    let y = area.top();
    let buf = f.buffer_mut();

    if (y..y + height).any(|j| (x - 2..area.right()).any(|i| buf[(i, j)].symbol() != " ")) {
        return None;
    }

    let straw = t.mark();
    let (shift, tufts, tips) = if swing {
        (1, "▄█▀███", "▀▀▄█")
    } else {
        (0, "▄▄▀████", "▀▀▄█▀")
    };
    for (dx, dy, cells, style) in [
        (8, 0, "▄█", straw),
        (6, 1, "▄█▀", straw),
        (3, 2, "▄▄", straw),
        (5, 2, "██▄", t.bar()),
        (shift, 3, tufts, straw),
        (2 + shift, 4, tips, straw),
    ] {
        buf.set_string(x + dx, y + dy, cells, style);
    }

    Some(Rect::new(x, y, width, height))
}

/// Context-dependent tag for result completeness.
pub fn completeness(app: &App) -> Option<(&'static str, bool)> {
    let d = app.data.as_ref()?;
    if d.result.info().interrupted {
        Some(("PARTIAL: interrupted", true))
    } else if !d.complete() {
        Some(("INCOMPLETE", true))
    } else {
        None
    }
}

fn rescan_status(app: &App) -> Option<String> {
    if app.data.is_none() || app.provisional() || !app.phase.scanning() {
        return None;
    }

    if matches!(app.request.scope, super::Scope::Applications(_))
        && app.phase == Phase::Scanning(crate::scanner::Phase::Complete)
    {
        return Some("Reading app records · Ctrl+C cancel".into());
    }

    if let Some(pending) = &app.switching {
        return Some(format!(
            "Pending · {} · {}",
            pending.title(),
            app.phase.label()
        ));
    }

    Some(if app.phase == Phase::Cancelling {
        "Cancelling rescan · keeping original".into()
    } else if app.view == View::Review {
        let phase = match app.phase {
            Phase::Scanning(crate::scanner::Phase::Complete) => "installing scan",
            _ => app.phase.label(),
        };
        format!(
            "Rescan in progress · {phase} · {:.0}s",
            app.elapsed().as_secs_f64()
        )
    } else {
        format!("⟳ rescan: {}", progress::summary(app))
    })
}

fn status_line(app: &App, t: Theme, w: usize) -> Line<'static> {
    if app.provisional()
        && (matches!(
            app.mode,
            Mode::Help { .. } | Mode::Details | Mode::Confirm(_)
        ) || matches!(&app.mode, Mode::Filter(form) if form.error.is_none()))
    {
        return Line::styled(
            format!(" {}", refresh_status(app, w.saturating_sub(1))),
            t.warn(),
        );
    }

    if let Mode::Filter(form) = &app.mode {
        let error = &form.error;
        let msg = error.as_deref().unwrap_or(if form.editing_age() {
            "Use 2h, 3d or 1w · blank clears bound"
        } else {
            "Filters never change totals."
        });

        return Line::styled(
            text::fit(&format!(" {msg}"), w).into_owned(),
            if error.is_some() { t.error() } else { t.dim() },
        );
    }

    if let Mode::Input {
        error: Some(error), ..
    } = &app.mode
    {
        return Line::styled(text::fit(error, w).into_owned(), t.error());
    }
    if (app.view != View::Review || app.review.input.is_none())
        && let Some(message) = rescan_status(app).or_else(|| app.message.clone())
    {
        let message =
            if app.provisional() && message == app.refresh_guidance() && text::width(&message) >= w
            {
                use super::sweep::ReportState;
                match app.report_state() {
                    ReportState::ScannerStopped => "Selection kept. Restart Sweep.",
                    ReportState::Retry => "Selection kept. Press r to retry.",
                    ReportState::Stopping => "Selection kept. Retry after stop.",
                    _ => "Selection kept. Sweep after refresh.",
                }
            } else {
                &message
            };
        return Line::from(Span::styled(
            text::fit(&format!(" {message}"), w).into_owned(),
            if t.retro()
                && (message.starts_with("Error: ") || message.starts_with("Rescan failed ·"))
            {
                t.error()
            } else {
                t.warn()
            },
        ));
    }
    if app.data.is_none() && app.phase.scanning() {
        return Line::styled(" Nothing is modified.", t.dim());
    }
    if app.view == View::Review {
        let status = review::status_for_width(app, w);
        if !t.retro() || app.review.input.is_some() {
            return Line::styled(
                text::fit(&status, w).into_owned(),
                if t.retro() { t.accent() } else { t.mark() },
            );
        }
        let (count, tail) = status.split_at(status.find(" · ").unwrap_or(status.len()));
        return fitted(
            vec![
                Span::styled(count.to_owned(), t.mark()),
                Span::styled(
                    tail.to_owned(),
                    if app.review.accounting_error.is_some() {
                        t.error()
                    } else {
                        t.plain()
                    },
                ),
            ],
            w,
        );
    }
    if app.provisional() {
        let totals = app.selection.totals;
        let mut parts = Vec::new();
        if totals.selected > 0 {
            parts.push(format!("{} selected", totals.selected));
            if app.sizes_visible() && !totals.unknown {
                parts.push(format!(
                    "{} allocated",
                    text::size(totals.allocated, totals.lower_bound)
                ));
            }
        }
        if app.scanner_lost {
            parts.push("Restart Sweep".into());
        } else if app.view == View::Explorer {
            if app.filter.needs_labels() {
                parts.push("Label filters pending".into());
            }
            if let Some(l) = &app.explorer.listing
                && l.hidden > 0
            {
                parts.push(format!("{} hidden", l.hidden));
            }
        }
        if parts.is_empty()
            && let Phase::Failed(reason) = &app.phase
        {
            parts.push(reason.clone());
        }
        return Line::styled(
            text::fit(&format!(" {}", parts.join(" · ")), w).into_owned(),
            t.mark(),
        );
    }
    let mut parts: Vec<String> = Vec::new();

    if app.view == View::Explorer
        && let Some(listing) = &app.explorer.listing
    {
        let f = &app.filter;
        if f.min_size > 0 {
            parts.push(format!("≥ {}", crate::report::format_bytes(f.min_size)));
        }
        if f.kind != super::state::TypeFilter::All {
            parts.push(f.kind.label().to_string());
        }
        if f.hide_hidden {
            parts.push("no dotfiles".into());
        }
        if f.incomplete_only {
            parts.push("incomplete only".into());
        }
        if let Some(e) = f.ecosystem {
            parts.push(format!("ecosystem {}", e.as_str()));
        }
        if let Some(k) = f.role {
            parts.push(format!("role {}", k.as_str()));
        }
        if f.unclassified {
            parts.push("unclassified only".into());
        }
        if f.needs_labels()
            && app
                .data
                .as_ref()
                .is_some_and(|d| !matches!(d.analysis, crate::tui::app::AnalysisState::Ready(_)))
        {
            parts.push("labels not available: label filters not applied".into());
        }
        if !app.query.is_empty() {
            parts.push(format!("name ~ {}", text::display(app.query.as_bytes())));
        }

        if parts.is_empty() && f.age.active() {
            parts.push("age".to_owned());
        }

        if !parts.is_empty() {
            parts = vec![format!(
                "filter: {} · {} hidden ({})",
                parts.join(", "),
                crate::report::format_ucount(listing.hidden as u64),
                crate::report::format_bytes(listing.hidden_value)
            )];
        }
    }
    let s = &app.selection.totals;
    let mut spans = Vec::new();
    if !parts.is_empty() {
        spans.push(Span::styled(
            format!(" {}", parts.join("   ")),
            if t.retro() { t.dim() } else { t.mark() },
        ));
    }
    if s.selected > 0 {
        let gap = if spans.is_empty() { " " } else { "   " };
        spans.push(Span::styled(
            format!("{gap}● {} selected", s.selected),
            t.mark(),
        ));
        spans.push(Span::styled(
            format!(
                " · {}{} allocated",
                if s.lower_bound { "≥ " } else { "" },
                crate::report::format_bytes(s.allocated)
            ),
            if !t.retro() {
                t.mark()
            } else if s.lower_bound {
                t.warn()
            } else {
                t.plain()
            },
        ));
        if let Some(count) = app.highlighted().and_then(|id| app.partial_selection(id)) {
            let hint = format!(" · {count} in this folder");
            if spans.iter().map(Span::width).sum::<usize>() + text::width(&hint) <= w {
                spans.push(Span::styled(hint, t.mark()));
            }
        }
    }
    if !parts.is_empty() && spans.iter().map(Span::width).sum::<usize>() > w {
        let hidden = app.explorer.listing.as_ref().map_or(0, |l| l.hidden);
        let selection = if s.selected > 0 {
            format!(
                " · {} selected · {}",
                s.selected,
                text::size(s.allocated, s.lower_bound)
            )
        } else {
            String::new()
        };
        let suffix = format!(" {hidden} hidden{selection}");
        let label = parts[0]
            .rsplit_once(" · ")
            .map_or("filter", |(label, _)| label);
        let room = w.saturating_sub(text::width(&suffix) + 1);
        return fitted(
            vec![
                Span::styled(format!(" {}", text::fit(label, room)), t.dim()),
                Span::styled(suffix, t.mark()),
            ],
            w,
        );
    }
    if s.selected > 0 && spans.iter().map(Span::width).sum::<usize>() > w {
        let summary = format!(
            " ● {} selected · {}",
            s.selected,
            text::size(s.allocated, s.lower_bound)
        );
        return Line::styled(text::fit(&summary, w).into_owned(), t.mark());
    }
    fitted(spans, w)
}

// Fit the complete visible string once. A style boundary must never move
// the ellipsis in status text.
fn fitted(mut spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
    let std::borrow::Cow::Owned(visible) = text::fit(&text, width) else {
        return Line::from(spans);
    };
    let Some(prefix) = visible.strip_suffix('…') else {
        return Line::default();
    };
    let mut left = prefix.len();
    for (i, span) in spans.iter_mut().enumerate() {
        if left <= span.content.len() {
            span.content.to_mut().truncate(left);
            span.content.to_mut().push('…');
            spans.truncate(i + 1);
            break;
        }
        left -= span.content.len();
    }
    Line::from(spans)
}

/// The entries the last rescan dropped from the selection, with reasons.
fn dropped(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, scroll: usize) -> Option<String> {
    let r = centered(area, 100, area.height);
    let inner_w = r.width.saturating_sub(2) as usize;
    let h = r.height.saturating_sub(2) as usize;
    let all = &app.selection.dropped;
    let top = scroll.min(all.len().saturating_sub(1));
    let lines: Vec<Line<'static>> = all
        .iter()
        .skip(top)
        .take(h)
        .map(|d| {
            let path = text::display_path(&d.path, &app.home);
            Line::from(vec![
                Span::styled(
                    text::fit(&format!(" {path}"), inner_w).into_owned(),
                    t.plain(),
                ),
                Span::styled(format!("  {}", d.reason.label()), t.dim()),
            ])
        })
        .collect();
    let below = all.len().saturating_sub(top + h);
    let title = format!(" Dropped by last rescan ({}) ", all.len());
    t.clear(f, r);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .block(Block::bordered().title(title)),
        r,
    );
    (below > 0).then(|| format!("↓{below} more"))
}

/// A centered rectangle of at most `w`×`h` inside `area`.
pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn modal(f: &mut Frame<'_>, t: Theme, area: Rect, title: &str, lines: Vec<Line<'static>>) {
    t.clear(f, area);
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(format!(" {title} "))),
        area,
    );
}

// Keep the insertion point and latest input visible, even after a wide paste.
fn editor(label: &str, input: &str, width: usize) -> String {
    let value = text::display(input.as_bytes());
    let space = width.saturating_sub(text::width(label) + 1);
    format!("{label}{}▏", text::fit_left(&value, space))
}

fn age_summary(f: &mut Frame<'_>, app: &App, t: Theme, row: Rect) {
    let (age, counts) = match app.view {
        View::Explorer => (
            app.filter.age,
            app.explorer
                .listing
                .as_ref()
                .map(|l| (l.unknown_mtime, l.partial_mtime)),
        ),
        View::Search => {
            let list = &app.search.list;
            let count = list
                .rows
                .as_ref()
                .filter(|_| list.pending.is_none())
                .map(|r| (r.unknown_mtime, r.partial_mtime));
            (app.search.age, count)
        }
        _ => return,
    };

    let tree = age.source() == AgeSource::Tree;
    let mut summary = format!(" {} Age", age.source().label());

    if !age.active() {
        summary.push_str(" · no bounds");
    }

    if let Some(bound) = age.older_than() {
        summary.push_str(&format!(" >{bound}"));
    }

    if let Some(bound) = age.newer_than() {
        summary.push_str(&format!(" <{bound}"));
    }

    let suffix = match counts {
        Some((unknown, partial)) if tree && age.active() => {
            let count = format!("Uncertain: {unknown} unknown, {partial} partial");

            if row.height > 1 {
                summary.push_str(" · ≥ partial");

                let count = if text::width(&count) + 1 > usize::from(row.width) {
                    format!("{unknown} unknown, {partial} partial")
                } else {
                    count
                };

                f.render_widget(
                    Paragraph::new(Span::styled(format!(" {count}"), t.dim())),
                    Rect::new(row.x, row.y + 1, row.width, 1),
                );
                String::new()
            } else {
                format!(" · {count}")
            }
        }
        Some((n, _)) if n > 0 => format!(" · {n} unknown"),
        _ if app.needs_tree(app.view) && row.width < 60 => " · ≥ partial".to_owned(),
        _ => String::new(),
    };

    let room = usize::from(row.width).saturating_sub(text::width(&suffix));
    let mut label = format!("{}{suffix}", text::fit(&summary, room));

    if row.width < 80
        && text::width(&label) + 8 <= usize::from(row.width)
        && app.mode == Mode::Normal
    {
        label.push_str(" · f age");
    }

    f.render_widget(
        Paragraph::new(Span::styled(label, t.bold())),
        Rect { height: 1, ..row },
    );
}

fn filter_form(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, form: &Form) {
    let mut rows = Vec::new();
    let width = usize::from(area.width.min(56)) - 4;

    if app.view == View::Explorer {
        let fl = &app.filter;
        let toggle = |yes| if yes { "yes" } else { "no" };
        rows.extend([
            editor(
                &format!("Minimum size ({}): ", app.measure.label()),
                &form.minimum,
                width,
            ),
            format!("Type:              {}", fl.kind.label()),
            format!("Hide dotfiles:     {}", toggle(fl.hide_hidden)),
            format!("Incomplete only:   {}", toggle(fl.incomplete_only)),
            format!(
                "Ecosystem:         {}",
                fl.ecosystem.map_or("any", |e| e.as_str())
            ),
            format!(
                "Role:              {}",
                fl.role.map_or("any", |k| k.as_str())
            ),
            format!("Unclassified only: {}", toggle(fl.unclassified)),
        ]);
    }

    rows.push(editor("Older than:        ", &form.older, width));
    rows.push(editor("Newer than:        ", &form.newer, width));
    let field = form.index(app.view);
    let r = centered(area, 56, rows.len() as u16 + 3);
    let height = usize::from(r.height.saturating_sub(3));
    let top = (field + 2)
        .saturating_sub(height)
        .min(rows.len().saturating_sub(height));

    let title = if height < rows.len() {
        format!("Filters · {}/{} · ↑↓", field + 1, rows.len())
    } else {
        "Filters".to_string()
    };

    let mut lines: Vec<_> = rows
        .iter()
        .enumerate()
        .skip(top)
        .take(height)
        .map(|(i, s)| {
            let style = if i == field { t.cursor() } else { t.plain() };

            let label = if i == field {
                s.as_str()
            } else {
                s.strip_suffix('▏').unwrap_or(s)
            };

            Line::from(Span::styled(
                text::pad(&format!(" {label}"), width + 1),
                style,
            ))
        })
        .collect();

    let source = match form.source {
        AgeSource::Entry => " Age fields: ← [Entry]  Tree →",
        AgeSource::Tree => " Age fields: ← Entry  [Tree] →",
    };

    lines.push(Line::styled(
        source,
        if form.editing_age() {
            t.bold()
        } else {
            t.dim()
        },
    ));
    modal(f, t, r, &title, lines);
}

fn confirm(f: &mut Frame<'_>, t: Theme, area: Rect, c: &Confirm) {
    let (title, messages): (&str, &[&str]) = match c {
        Confirm::ClearSelection => (
            "Confirm",
            &["Clear the whole selection? (nothing on disk changes)"],
        ),
        Confirm::Rescan(_) => (
            "Rescan?",
            &[
                "Storage selections follow the same object at the same path.",
                "Success clears the Review selection, plan and estimates.",
                "Cancellation or failure keeps the original scan and selections.",
            ],
        ),
    };
    let width = area.width.min(60);
    let lines: Vec<Line<'static>> = messages
        .iter()
        .flat_map(|message| details::wrap(message, width.saturating_sub(3) as usize))
        .map(|line| Line::from(format!(" {line}")))
        .collect();
    let rect = centered(area, width, lines.len() as u16 + 2);
    modal(f, t, rect, title, lines);
}

fn hints(app: &App) -> Vec<Hint> {
    let page = hint("PgUp/PgDn page").secondary();
    let ends = hint("Home/End first/last").secondary();
    let close = hint("Esc close").essential();
    match &app.mode {
        Mode::Scope(_) => Vec::new(),
        Mode::Applications => applications::hints(app),
        Mode::Diagnostics => diagnostics::hints(app),
        Mode::Input { kind, .. } => match kind {
            InputKind::Search => vec![
                hint("↑↓ move"),
                hint("^T type").secondary(),
                hint("^N name/path").secondary(),
                hint("Enter done"),
                hint("Esc leave").essential(),
            ],
            InputKind::Threshold => vec![hint("Enter apply"), hint("Esc cancel").essential()],
            InputKind::Local => vec![
                hint("↑↓ move"),
                hint("Enter keep"),
                hint("Esc clear").essential(),
            ],
        },
        Mode::Filter(form) if form.editing_age() => vec![
            hint("↑↓ field").compact("↑↓"),
            hint("Enter apply").essential(),
            hint("^U clear"),
            hint("Esc discard").essential(),
        ],
        Mode::Filter(form) => vec![
            hint("↑↓ field"),
            if form.editing_size() {
                hint("Enter close")
            } else {
                hint("Space/Enter change").compact("Enter change")
            },
            hint("^R reset"),
            close,
        ],
        Mode::Confirm(_) => confirm_hints(),
        Mode::Help { .. } | Mode::Dropped { .. } | Mode::Details => {
            vec![scroll(), page, ends, close]
        }
        Mode::Normal if app.data.is_none() => progress::hints(app),
        Mode::Normal if app.view == View::Review => review::hints(app),
        Mode::Normal if app.details_focus => vec![
            scroll(),
            page,
            ends,
            hint("i close"),
            hint("Esc back to list").compact("Esc back").essential(),
        ],
        Mode::Normal => browse_hints(app),
    }
}

fn confirm_hints() -> Vec<Hint> {
    vec![hint("y/Enter confirm"), hint("n/Esc cancel").essential()]
}

fn browse_hints(app: &App) -> Vec<Hint> {
    use super::app::ArtMode;

    if app.switching.is_some() {
        return vec![
            hint("↑↓ move"),
            hint("Tab views"),
            hint("Esc/Ctrl+C cancel").essential(),
            hint("q quit").essential(),
        ];
    }

    let mut keys = Vec::new();
    let entry = app.highlighted().is_some();
    if app.list_len() > 0 {
        let movement = hint("↑↓ move");
        keys.push(if app.provisional() {
            movement.secondary()
        } else {
            movement
        });
    }
    if app.view == View::Explorer {
        keys.push(hint("← up").secondary());
    }
    if app.view == View::Artifacts && app.artifacts.mode == ArtMode::Groups {
        if app.list_len() > 0 {
            keys.push(hint("Enter sources").compact("Enter open"));
        }
    } else if entry {
        let open = match app.view {
            View::Explorer | View::Overview => hint("Enter open"),
            _ => hint("Enter go to"),
        };
        let mark = if app.view == View::Selection {
            hint("Space/- unmark").compact("- unmark")
        } else {
            hint("Space select").compact("Space mark")
        };
        if app.provisional() {
            keys.extend([open.compact("Enter"), mark.essential()]);
        } else {
            keys.extend([open, mark]);
        }
    }
    if app.sweep_eligible() && !app.selection.set.is_empty() {
        keys.push(
            hint("W Sweep selected")
                .compact("W Sweep")
                .essential()
                .danger(true),
        );
    }
    if app.sweep.record.is_some() {
        keys.push(hint("V report").essential());
    }
    match app.view {
        View::Explorer => {
            keys.extend([hint("/ filter").secondary(), hint("f filters").secondary()]);
            if !app.query.is_empty() || app.filter != super::state::Filter::default() {
                keys.push(hint("c clear filters").compact("c clear"));
            }
        }
        View::Selection => {
            if entry {
                keys.push(hint("U clear all").compact("U clear"));
            }
            if !app.selection.dropped.is_empty() {
                keys.push(hint("D dropped by rescan").compact("D dropped").essential());
            }
        }
        View::Search if !app.queries_lost => {
            keys.push(hint("f age"));

            if app.search.age != Default::default() {
                keys.push(hint("c clear age"));
            }

            let edit = hint("/ edit query").compact("/ edit");
            keys.push(if app.provisional() && entry {
                edit
            } else {
                edit.essential()
            });
        }
        View::Files if !app.queries_lost => {
            keys.extend([hint("t threshold"), hint("/ filter").secondary()]);
            if !app.files.text.is_empty() {
                keys.push(hint("c clear filter").compact("c clear"));
            }
        }
        View::Artifacts if app.artifacts.mode == ArtMode::Groups && app.analysis().is_some() => {
            keys.extend([
                hint("g grouping").compact("g group"),
                hint("u unclassified").secondary(),
            ]);
        }
        View::Overview => {
            if !app.scanner_lost && app.phase == Phase::Browsing && !app.provisional() {
                let change = hint("O Change scope").essential();
                keys.push(if app.size.0 < 80 {
                    change.compact("O scope")
                } else {
                    change
                });
            }

            keys.push(hint("Tab views").secondary());
        }
        _ => {}
    }
    if app.view == View::Explorer
        || (!app.queries_lost && matches!(app.view, View::Search | View::Files))
    {
        keys.push(hint("s/S sort").secondary());
    }
    keys.push(hint("m measure").secondary());
    if entry {
        keys.push(hint("i/I details").secondary());
    }
    if !app.queries_lost && app.view != View::Search {
        keys.push(hint("F search").secondary());
    }
    if !app.scanner_lost && !app.phase.scanning() {
        keys.push(if app.provisional() {
            hint("r retry refresh").compact("r retry").essential()
        } else {
            hint("r rescan").secondary()
        });
    }
    if app.view == View::Overview
        && app.data.as_ref().is_some_and(|d| {
            let totals = d.projection.totals(&d.result);
            totals.warnings > 0 || totals.skipped > 0 || !d.complete() || !d.fallbacks().is_empty()
        })
    {
        keys.push(hint("e Diagnostics").essential());
    }

    if app.applications.index.is_some() && !app.diagnostics.visiting() {
        keys.push(hint("A Applications").compact("A apps"));
    }

    keys.push(if app.provisional() {
        hint("? help")
    } else {
        hint("? help").essential()
    });
    if app.details && entry {
        keys.push(hint("Esc close panel").compact("Esc close").essential());
    } else if app.diagnostics.visiting() {
        keys.push(hint("Esc Diagnostics").compact("Esc back").essential());
    } else if app.applications.visiting() {
        keys.push(hint("Esc Applications").compact("Esc back").essential());
    } else if app.view == View::Artifacts && app.artifacts.mode != ArtMode::Groups {
        keys.push(hint("Esc back").essential());
    }
    if app.refreshing() && app.phase != Phase::Cancelling {
        keys.push(hint("x/Ctrl+C stop").compact("x stop").essential());
    } else {
        progress::rescan_keys(app, &mut keys);
    }
    keys.push(hint("q quit").essential());
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn broom_requires_clear_space() {
        let mut terminal = Terminal::new(TestBackend::new(68, 7)).unwrap();
        let area = Rect::new(2, 1, 64, 5);
        let left = area.right() - 12;
        for (bounds, x, y, text) in [
            (Rect::new(2, 1, 63, 5), 0, 0, ""),
            (Rect::new(2, 1, 64, 4), 0, 0, ""),
            (area, left, 1, "!"), // occupied even where the drawing has a gap
            (area, left + 6, 5, "!"),
            (area, area.right() - 1, 4, "!"),
            (area, left - 2, 3, "界"),
            (area, left - 1, 4, "界"),
        ] {
            let mut f = terminal.get_frame();
            let buf = f.buffer_mut();
            buf.reset();
            buf.set_string(x, y, text, Theme::Paper.error());
            let before = buf.clone();
            broom(&mut f, Theme::Paper, bounds, false);
            assert_eq!(f.buffer_mut(), &before);
        }

        let mut f = terminal.get_frame();
        f.buffer_mut().reset();
        f.buffer_mut()
            .set_string(left - 4, 3, "界", Theme::Paper.error());
        let mut expected = f.buffer_mut().clone();
        broom(&mut f, Theme::Paper, area, true);
        let actual = f.buffer_mut();
        assert_ne!(actual, &expected);
        for y in area.top()..area.bottom() {
            for x in left..left + 10 {
                expected[(x, y)] = actual[(x, y)].clone();
            }
        }
        assert_eq!(actual, &expected);
    }
}
