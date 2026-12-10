//! Rendering. Every function here takes `&App` and draws into a frame: no
//! filesystem access, no scans, no sorting, no threads. Lists render only
//! their visible rows. All entry names pass through [`super::text`].
//!
//! Screen layout (rows): header · context line · body · status · key hints.

mod artifacts;
pub mod details;
mod explorer;
mod help;
mod lists;
mod overview;
mod progress;
pub mod review;

use super::app::{App, Confirm, InputKind, Mode, Phase, View};
use super::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// Smallest usable terminal.
pub const MIN_WIDTH: u16 = 40;
pub const MIN_HEIGHT: u16 = 10;

/// Width from which details are a side panel.
pub const PANEL_WIDTH: u16 = 46;

/// Restrained styling that works on light and dark themes: emphasis by
/// reverse video, bold and dim; colour only for warnings and marks, and
/// none at all with `NO_COLOR`.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    color: bool,
}

impl Theme {
    pub fn new(color: bool) -> Theme {
        Theme { color }
    }
    pub fn plain(self) -> Style {
        Style::new()
    }
    pub fn dim(self) -> Style {
        Style::new().add_modifier(Modifier::DIM)
    }
    pub fn bold(self) -> Style {
        Style::new().add_modifier(Modifier::BOLD)
    }
    pub fn cursor(self) -> Style {
        Style::new().add_modifier(Modifier::REVERSED)
    }
    pub fn warn(self) -> Style {
        if self.color {
            Style::new().fg(Color::Yellow)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        }
    }
    pub fn error(self) -> Style {
        if self.color {
            Style::new().fg(Color::Red)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        }
    }
    pub fn mark(self) -> Style {
        if self.color {
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        }
    }
    pub fn bar(self) -> Style {
        if self.color {
            Style::new().fg(Color::Blue)
        } else {
            Style::new()
        }
    }
}

/// List rows the current view shows (also the page size).
pub fn list_rows(app: &App) -> usize {
    let h = app.size.1 as usize;
    let body = h.saturating_sub(4);
    let extra = match app.view {
        View::Overview => overview::HEADER_LINES + 1,
        View::Explorer | View::Files | View::Search | View::Artifacts | View::Review => 1,
        View::Selection => lists::SELECTION_HEADER_LINES + 1,
    };
    body.saturating_sub(extra).max(1)
}

/// Draws the whole screen.
pub fn render(f: &mut Frame<'_>, app: &App) {
    let area = f.area();
    let t = Theme::new(app.color);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let prefix = if app.view == View::Review {
            "READ-ONLY REVIEW · "
        } else {
            ""
        };
        let msg = format!(
            "{prefix}Terminal too small ({}×{}); need at least {MIN_WIDTH}×{MIN_HEIGHT}. q quits.",
            area.width, area.height
        );
        f.render_widget(
            Paragraph::new(text::fit(&msg, area.width as usize).into_owned()),
            area,
        );
        return;
    }
    let w = area.width;
    let header = Rect::new(area.x, area.y, w, 1);
    let context = Rect::new(area.x, area.y + 1, w, 1);
    let body = Rect::new(area.x, area.y + 2, w, area.height - 4);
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
        Paragraph::new(Span::styled(
            text::fit(&hints_text(app), w as usize).into_owned(),
            t.dim(),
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
    let mut spans = vec![Span::styled(brand, t.cursor())];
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
        let style = if *v == app.view { t.bold() } else { t.dim() };
        spans.push(Span::styled(label, style));
    }
    spans.push(Span::raw(" ".repeat(room - used)));
    spans.push(Span::styled(right, t.dim()));
    Line::from(spans)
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

fn status_line(app: &App, t: Theme, w: usize) -> Line<'static> {
    if app.view == View::Review {
        let message = app
            .message
            .as_ref()
            .map_or_else(|| review::status(app), Clone::clone);
        return Line::from(Span::styled(text::fit(&message, w).into_owned(), t.mark()));
    }
    if let Some(m) = &app.message {
        return Line::from(Span::styled(
            text::fit(&format!(" {m}"), w).into_owned(),
            t.warn(),
        ));
    }
    if app.data.is_some() && app.phase.scanning() {
        return Line::from(Span::styled(
            text::fit(&format!(" ⟳ rescan: {}", progress::summary(app)), w).into_owned(),
            t.warn(),
        ));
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
    if s.selected > 0 {
        parts.push(format!(
            "● {} selected · {}{} allocated",
            s.selected,
            if s.lower_bound { "≥ " } else { "" },
            crate::report::format_bytes(s.allocated)
        ));
    }
    if parts.is_empty() {
        return Line::default();
    }
    Line::from(Span::styled(
        text::fit(&format!(" {}", parts.join("   ")), w).into_owned(),
        t.mark(),
    ))
}

fn hints_text(app: &App) -> String {
    let h = match &app.mode {
        Mode::Input {
            kind: InputKind::Search,
            ..
        } => {
            " type to search · ^T type · ^N name/path · >100MB min size · ↑↓ move · Enter done · Esc leave"
        }
        Mode::Input {
            kind: InputKind::Threshold,
            ..
        } => " size such as 500MB, 1.5GB or 0 for all · Enter apply · Esc cancel",
        Mode::Input { .. } => " type to filter · ↑↓ move · Enter keep · Esc clear",
        Mode::Filter { .. } => {
            " ↑↓ field · Space change · type a size · ^R reset · Esc/Enter close"
        }
        Mode::Confirm(_) => " y confirm · n cancel",
        Mode::Help { .. } => " ↑↓ scroll · Esc close",
        Mode::Details => " ↑↓ scroll · PgUp/PgDn page · g/G top/end · Esc close",
        Mode::Dropped { .. } => " ↑↓ scroll · Esc close",
        Mode::Normal if app.details_focus => {
            " details: ↑↓ scroll · PgUp/PgDn page · g/G top/end · Esc back to the list · i close"
        }
        Mode::Normal => {
            if app.data.is_none() {
                return match app.phase {
                    Phase::Failed(_) => " r scan again · q quit".into(),
                    _ => " Ctrl+C stop and browse what was found · q quit".into(),
                };
            }
            match app.view {
                View::Review => review::hints(app),
                View::Overview => {
                    " ↑↓ move · Enter open · Tab views · m measure · i/I details · F search · r rescan · ? help · q quit"
                }
                View::Explorer => {
                    " ↑↓ move · Enter open · ← up · Space select · s/S sort · m measure · / filter · f filters · i/I details · F search · ? help · q quit"
                }
                View::Files => {
                    " ↑↓ move · Enter go to · Space select · t threshold · / filter · s/S sort · m measure · i/I details · ? help"
                }
                View::Search => {
                    " / edit query · Enter go to · Space select · s/S sort · i/I details · ? help"
                }
                View::Artifacts => match app.artifacts.mode {
                    crate::tui::app::ArtMode::Groups => {
                        " ↑↓ move · Enter artifacts of the group · g grouping · u unclassified · m measure · i/I details · ? help"
                    }
                    _ => {
                        " ↑↓ move · Enter go to · Space select · Esc back · m measure · i/I details · ? help"
                    }
                },
                View::Selection => {
                    if app.selection.dropped.is_empty() {
                        " Enter go to · Space/- remove · U clear all · i/I details · ? help"
                    } else {
                        " Enter go to · Space/- remove · U clear all · D dropped by rescan · i/I details · ? help"
                    }
                }
            }
        }
    };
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
    f.render_widget(Clear, r);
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

fn modal(f: &mut Frame<'_>, area: Rect, title: &str, lines: Vec<Line<'static>>) {
    f.render_widget(Clear, area);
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
    modal(f, r, "Filters", lines);
}

fn confirm(f: &mut Frame<'_>, t: Theme, area: Rect, c: &Confirm) {
    let msg = match c {
        Confirm::ClearSelection => "Clear the whole selection? (nothing on disk changes)",
        Confirm::Rescan(_) => {
            "Rescan? Storage selections follow the same object at the same path. A new scan clears cleanup review selections. Cancellation keeps the original scan."
        }
    };
    let r = centered(area, 60, 6);
    let inner = r.width.saturating_sub(2) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let words: Vec<&str> = msg.split(' ').collect();
    let mut cur = String::from(" ");
    for w in words {
        if text::width(&cur) + text::width(w) + 1 > inner {
            lines.push(Line::from(cur.clone()));
            cur = String::from(" ");
        }
        cur.push_str(w);
        cur.push(' ');
    }
    lines.push(Line::from(cur));
    lines.push(Line::from(Span::styled(" y yes · n no", t.dim())));
    modal(f, r, "Confirm", lines);
}
