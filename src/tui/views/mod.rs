//! Rendering. Every function here takes `&App` and draws into a frame: no
//! filesystem access, no scans, no sorting, no threads. Lists render only
//! their visible rows. All entry names pass through [`super::text`].
//!
//! Screen layout (rows): header · context line · body · status · key hints.

mod artifacts;
pub mod details;
mod explorer;
pub(super) mod help;
mod lists;
mod manual;
pub(super) use manual::{preview_lines, sweep_lines};
mod overview;
mod progress;
pub mod review;
mod theme;
pub use theme::Theme;

use super::app::{App, Confirm, InputKind, Mode, Phase, View};
use super::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// Smallest usable terminal.
pub const MIN_WIDTH: u16 = 40;
pub const MIN_HEIGHT: u16 = 10;

/// Width from which details are a side panel.
pub const PANEL_WIDTH: u16 = 46;

pub(super) fn body_rect(area: Rect) -> Rect {
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        return Rect::default();
    }
    Rect::new(area.x, area.y + 2, area.width, area.height - 4)
}

/// List rows for a view (also its page size).
pub fn list_rows(app: &App) -> usize {
    list_rows_for(app, app.view)
}

pub(super) fn list_rows_for(app: &App, view: View) -> usize {
    if view == View::Review {
        return review::layout_for_app(app).rows.height as usize;
    }
    let body = app.size.1.saturating_sub(4) as usize;
    let extra = match view {
        View::Overview => overview::HEADER_LINES + 1,
        View::Selection => lists::SELECTION_HEADER_LINES + 1,
        _ => 1,
    };
    body.saturating_sub(extra).max(1)
}

/// Draws the whole screen.
pub fn render(f: &mut Frame<'_>, app: &App) {
    let area = f.area();
    let t = app.theme;
    t.paint(f, area);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let context = match app.sweep.page {
            super::sweep::Page::Running | super::sweep::Page::Preparing if app.sweep.cancelling => {
                "Cancellation requested"
            }
            super::sweep::Page::Running | super::sweep::Page::Preparing => "x cancel Sweep",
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
        f.render_widget(
            Paragraph::new(vec![
                Line::styled(
                    text::fit(&msg, w).into_owned(),
                    if t.retro() { t.warn() } else { t.plain() },
                ),
                Line::styled(
                    text::fit(exit, w).into_owned(),
                    if t.retro() { t.accent() } else { t.plain() },
                ),
                Line::from(text::fit(context, w).into_owned()),
            ]),
            area,
        );
        return;
    }
    if app.sweep.page != super::sweep::Page::Closed {
        manual::render(f, app, t, area);
        return;
    }
    let w = area.width;
    let header = Rect::new(area.x, area.y, w, 1);
    let context = Rect::new(area.x, area.y + 1, w, 1);
    let body = body_rect(area);
    let status = Rect::new(area.x, area.y + area.height - 2, w, 1);
    let hints = Rect::new(area.x, area.y + area.height - 1, w, 1);

    f.render_widget(Paragraph::new(header_line(app, t, w as usize)), header);
    if app.data.is_none() {
        progress::render(f, app, t, context, body);
    } else if app.view == View::Review {
        review::render(f, app, t, context, body);
    } else {
        let (main, panel) = if app.details && app.details_as_panel() && app.highlighted().is_some()
        {
            let pw = PANEL_WIDTH.min(w / 2);
            (
                Rect::new(body.x, body.y, w - pw, body.height),
                Some(Rect::new(body.x + w - pw, body.y, pw, body.height)),
            )
        } else {
            (body, None)
        };
        match app.view {
            View::Overview => overview::render(f, app, t, context, main),
            View::Explorer => explorer::render(f, app, t, context, main),
            View::Files => lists::render_files(f, app, t, context, main),
            View::Search => lists::render_search(f, app, t, context, main),
            View::Selection => lists::render_selection(f, app, t, context, main),
            View::Artifacts => artifacts::render(f, app, t, context, main),
            View::Review => {}
        }
        if let (Some(p), Some(id)) = (panel, app.highlighted()) {
            details::render_panel(f, app, t, p, id);
        }
    }
    f.render_widget(Paragraph::new(status_line(app, t, w as usize)), status);
    f.render_widget(
        Paragraph::new(hints_line(
            t,
            &hints_markup(app),
            w as usize,
            t.dim(),
            Some("W"),
        )),
        hints,
    );
    match &app.mode {
        Mode::Help { scroll } => help::render(f, app, t, area, *scroll),
        Mode::Details => {
            if let Some(id) = app.highlighted() {
                details::render_modal(f, app, t, area, id);
            }
        }
        Mode::Filter {
            field,
            min_text,
            error,
        } => filter_form(f, app, t, area, *field, min_text, error.as_deref()),
        Mode::Confirm(c) => confirm(f, t, area, c),
        Mode::Dropped { scroll } => dropped(f, app, t, area, *scroll),
        Mode::Normal | Mode::Input { .. } => {}
    }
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
    let room = w.saturating_sub(text::width(brand) + text::width(&right));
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
fn broom(f: &mut Frame<'_>, t: Theme, area: Rect, swing: bool) {
    if !t.retro() || area.width < 64 || area.height < 5 {
        return;
    }
    let x = area.right() - 12;
    let y = area.top();
    let buf = f.buffer_mut();
    if (y..y + 5).any(|j| (x - 2..area.right()).any(|i| buf[(i, j)].symbol() != " ")) {
        return;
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
    if app.data.is_none() || !app.phase.scanning() {
        return None;
    }
    Some(if app.phase == Phase::Cancelling {
        "Cancelling rescan · Ctrl+C again quits".into()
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
    if (app.view != View::Review || app.review.input.is_none())
        && let Some(message) = rescan_status(app).or_else(|| app.message.clone())
    {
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
    if app.view == View::Review {
        let status = review::status(app);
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
    let mut parts: Vec<String> = Vec::new();
    if app.view == View::Explorer {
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
        if !parts.is_empty() {
            let hidden = app.explorer.listing.as_ref().map_or(0, |l| l.hidden);
            let hv = app.explorer.listing.as_ref().map_or(0, |l| l.hidden_value);
            parts = vec![format!(
                "filter: {} · {} hidden ({}) · c clears",
                parts.join(", "),
                crate::report::format_ucount(hidden as u64),
                crate::report::format_bytes(hv)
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
    fitted(spans, w)
}

// Fit the complete visible string once. A style boundary must never move
// the ellipsis or change which keys fit.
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

// Only static UI hints use |key| markup. User input and paths never pass
// through this function.
fn hints_line(
    t: Theme,
    hints: &str,
    width: usize,
    baseline: Style,
    danger: Option<&str>,
) -> Line<'static> {
    if !t.retro() {
        let plain = hints.replace('|', "");
        return Line::styled(text::fit(&plain, width).into_owned(), baseline);
    }
    let spans = hints
        .split('|')
        .enumerate()
        .map(|(i, s)| {
            let style = if i % 2 == 0 {
                t.dim()
            } else if Some(s) == danger {
                t.error()
            } else {
                t.accent()
            };
            Span::styled(s.to_owned(), style)
        })
        .collect();
    fitted(spans, width)
}

fn hints_markup(app: &App) -> String {
    let h = match &app.mode {
        Mode::Input {
            kind: InputKind::Search,
            ..
        } => {
            " type to search · |^T| type · |^N| name/path · >100MB min size · |↑↓| move · |Enter| done · |Esc| leave"
        }
        Mode::Input {
            kind: InputKind::Threshold,
            ..
        } => " size such as 500MB, 1.5GB or 0 for all · |Enter| apply · |Esc| cancel",
        Mode::Input { .. } => " type to filter · |↑↓| move · |Enter| keep · |Esc| clear",
        Mode::Filter { .. } => {
            " |↑↓| field · |Space| change · type a size · |^R| reset · |Esc/Enter| close"
        }
        Mode::Confirm(_) => " |y| confirm · |n| cancel",
        Mode::Help { .. } => " |↑↓| scroll · |Esc| close",
        Mode::Details => " |↑↓| scroll · |PgUp/PgDn| page · |g/G| top/end · |Esc| close",
        Mode::Dropped { .. } => " |↑↓| scroll · |Esc| close",
        Mode::Normal if app.view != View::Review && app.details_focus => {
            " details: |↑↓| scroll · |PgUp/PgDn| page · |g/G| top/end · |Esc| back to the list · |i| close"
        }
        Mode::Normal => {
            if app.data.is_none() {
                return match app.phase {
                    Phase::Failed(_) => " |r| scan again · |q| quit".into(),
                    _ => " |Ctrl+C| stop and browse what was found · |q| quit".into(),
                };
            }
            match app.view {
                View::Review => review::hint_markup(app),
                View::Overview => {
                    " |↑↓| move · |Enter| open · |Tab| views · |m| measure · |i/I| details · |F| search · |r| rescan · |?| help · |q| quit"
                }
                View::Explorer => {
                    " |↑↓| move · |Enter| open · |←| up · |Space| select · |s/S| sort · |m| measure · |/| filter · |f| filters · |i/I| details · |F| search · |?| help · |q| quit"
                }
                View::Files => {
                    " |↑↓| move · |Enter| go to · |Space| select · |t| threshold · |/| filter · |s/S| sort · |m| measure · |i/I| details · |?| help"
                }
                View::Search => {
                    " |/| edit query · |Enter| go to · |Space| select · |s/S| sort · |i/I| details · |?| help"
                }
                View::Artifacts => match app.artifacts.mode {
                    crate::tui::app::ArtMode::Groups => {
                        " |↑↓| move · |Enter| artifacts of the group · |g| grouping · |u| unclassified · |m| measure · |i/I| details · |?| help"
                    }
                    _ => {
                        " |↑↓| move · |Enter| go to · |Space| select · |Esc| back · |m| measure · |i/I| details · |?| help"
                    }
                },
                View::Selection => {
                    if app.selection.dropped.is_empty() {
                        " |Enter| go to · |Space/-| remove · |U| clear all · |i/I| details · |?| help"
                    } else {
                        " |Enter| go to · |Space/-| remove · |U| clear all · |D| dropped by rescan · |i/I| details · |?| help"
                    }
                }
            }
        }
    };
    if app.view != View::Review
        && app.mode == Mode::Normal
        && !app.details_focus
        && app.data.is_some()
    {
        let sweep = if !app.sweep.available {
            "W Sweep unavailable"
        } else {
            "|W| Sweep selected"
        };
        let report = if app.sweep.record.is_some() {
            " · |V| report"
        } else {
            ""
        };
        return format!(" {sweep}{report} ·{h}");
    }
    h.to_string()
}

/// The entries the last rescan dropped from the selection, with reasons.
fn dropped(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, scroll: usize) {
    let r = centered(area, 100, area.height.saturating_sub(2));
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
    let mut title = format!(
        " Dropped from the selection by the last rescan ({}) · Esc closes ",
        all.len()
    );
    if below > 0 {
        title.push_str(&format!("↓{below} more "));
    }
    t.clear(f, r);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .block(Block::bordered().title(title)),
        r,
    );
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

fn filter_form(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    area: Rect,
    field: usize,
    min_text: &str,
    error: Option<&str>,
) {
    let fl = &app.filter;
    let rows = [
        format!(
            "Minimum size ({}): {}▏",
            app.measure.label(),
            text::display(min_text.as_bytes())
        ),
        format!("Type:              {}", fl.kind.label()),
        format!(
            "Hide dotfiles:     {}",
            if fl.hide_hidden { "yes" } else { "no" }
        ),
        format!(
            "Incomplete only:   {}",
            if fl.incomplete_only { "yes" } else { "no" }
        ),
        format!(
            "Ecosystem:         {}",
            fl.ecosystem.map_or("any", |e| e.as_str())
        ),
        format!(
            "Role:              {}",
            fl.role.map_or("any", |k| k.as_str())
        ),
        format!(
            "Unclassified only: {}",
            if fl.unclassified { "yes" } else { "no" }
        ),
    ];
    let r = centered(area, 56, 13);
    let inner = r.width.saturating_sub(4) as usize;
    let mut lines: Vec<Line<'static>> = rows
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let st = if i == field { t.cursor() } else { t.plain() };
            Line::from(Span::styled(text::pad(&format!(" {s}"), inner), st))
        })
        .collect();
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        text::fit(
            &match error {
                Some(e) => format!(" {e}"),
                None => " Filters change only what is shown, never totals.".into(),
            },
            inner,
        )
        .into_owned(),
        if error.is_some() { t.error() } else { t.dim() },
    )));
    modal(f, t, r, "Filters", lines);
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
    let mut lines: Vec<Line<'static>> = messages
        .iter()
        .flat_map(|message| details::wrap(message, width.saturating_sub(3) as usize))
        .map(|line| Line::from(format!(" {line}")))
        .collect();
    lines.push(hints_line(
        t,
        " |y| yes · |n| no",
        width as usize,
        t.dim(),
        None,
    ));
    let rect = centered(area, width, lines.len() as u16 + 2);
    modal(f, t, rect, title, lines);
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
