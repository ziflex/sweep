//! Read-only application comparisons, with a focused panel on wide terminals.

use super::{App, Hint, Theme, footer, hint, text};
use crate::tui::applications::{Browser, Page};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, content: Rect) -> Line<'static> {
    let browser = &app.applications;
    let Some(index) = &browser.index else {
        return Line::default();
    };
    let width = usize::from(content.width);
    let page = browser.page;

    let title = match page {
        Page::List => "Applications",
        Page::Details => "Applications · Details",
        Page::Caches => "Applications · Caches",
        Page::Coverage => "Applications · Coverage",
        Page::Help => "Applications · Help",
    };

    let order = if browser.ascending { "↑" } else { "↓" };

    let label = if page == Page::List {
        format!(" Allocated {order}")
    } else {
        String::new()
    };

    let header = Line::from(vec![
        Span::styled(format!(" {title} "), t.badge()),
        Span::styled(" read-only", t.dim()),
        Span::styled(label, t.accent()),
    ]);
    let gaps = if index.gaps { "gaps" } else { "scope" };

    let context = if page == Page::Caches {
        if browser.cache_entry().is_some() {
            let hint = if index.gaps { "gaps" } else { "info" };
            format!(" Possible match · may be shared · c {hint}")
        } else {
            " No measured cache · c coverage".into()
        }
    } else if width >= 80 {
        let action = if index.gaps {
            "c shows gaps"
        } else {
            "c coverage"
        };

        format!(" {} · selected locations only · {action}", index.summary)
    } else {
        format!(" {} · c {gaps}", index.summary)
    };

    let style = if index.gaps { t.warn() } else { t.dim() };

    f.render_widget(
        Paragraph::new(vec![header, Line::styled(context, style)]),
        Rect {
            height: 2,
            ..content
        },
    );
    let body = Rect::new(content.x, content.y + 2, content.width, content.height - 2);
    // The backend can resize between the last Resize message and this
    // draw. Always place panels inside the actual frame.
    let panel = Browser::panel_width(body.width, page);
    let split = panel < body.width;

    if page == Page::List || split {
        let area = Rect {
            width: if split {
                body.width - panel
            } else {
                body.width
            },
            ..body
        };
        render_list(f, browser, area, t);
    }

    if page != Page::List {
        let area = Rect::new(body.right() - panel, body.y, panel, body.height);
        let prefix = if split { "│ " } else { " " };
        let lines: Vec<Line<'_>> = browser
            .lines
            .iter()
            .skip(browser.scroll)
            .take(usize::from(area.height))
            .map(|s| {
                Line::from(vec![
                    Span::styled(prefix, t.accent()),
                    Span::raw(s.as_str()),
                ])
            })
            .collect();
        f.render_widget(Paragraph::new(lines), area);
    }

    status(app, t, body, index.rows.len())
}

fn status(app: &App, t: Theme, body: Rect, count: usize) -> Line<'static> {
    let browser = &app.applications;
    let width = usize::from(body.width);

    if let Some(status) = super::rescan_status(app).or_else(|| app.message.clone()) {
        return Line::styled(
            text::fit(&format!(" {status}"), width).into_owned(),
            t.warn(),
        );
    }

    if browser.page != Page::List {
        let more = browser
            .lines
            .len()
            .saturating_sub(browser.scroll + usize::from(body.height));
        return Line::styled(format!(" {} above · {more} below", browser.scroll), t.dim());
    }

    if let Some(row) = browser.current() {
        let position = format!(" {}/{}  ", browser.cursor.index + 1, count);
        let room = width.saturating_sub(position.len());

        let status = if row.gap || width >= 60 {
            text::fit(&row.note, room)
        } else {
            text::fit_left(&row.path, room)
        };

        return Line::styled(format!("{position}{status}"), t.plain());
    }

    Line::styled(" Esc to browse, then O for scope", t.dim())
}

fn render_list(f: &mut Frame<'_>, browser: &Browser, area: Rect, t: Theme) {
    let w = usize::from(area.width);
    let mut lines = Vec::new();

    for i in browser.cursor.offset..browser.cursor.offset + usize::from(area.height) {
        let Some(row) = browser.item(i) else { break };
        let selected = i == browser.cursor.index;
        let style = t.row(selected);
        let marker = if selected { "› " } else { "  " };
        let mut spans = vec![Span::raw(marker)];

        let prefix_width = if row.entry.is_none() {
            spans.push(Span::styled("Installation size unknown  ", style.warning));
            29
        } else if w < 60 {
            spans.push(Span::raw(text::rpad(&row.size, 10)));
            spans.push(Span::styled(format!(" {:9} ", row.kind), style.secondary));
            23
        } else {
            spans.push(Span::raw(text::rpad(&row.size, 12)));
            spans.push(Span::styled(format!("  {:9}  ", row.kind), style.secondary));
            27
        };

        let available = w.saturating_sub(prefix_width);

        if w >= 60 {
            let label = (available / 3).clamp(14, 35);
            spans.push(Span::raw(text::pad(&row.label, label)));
            spans.push(Span::styled(
                format!(
                    "  {}",
                    text::fit_left(&row.path, available.saturating_sub(label + 2))
                ),
                style.secondary,
            ));
        } else {
            spans.push(Span::raw(text::fit(&row.label, available).into_owned()));
        }

        lines.push(style.finish(Line::from(spans), w));
    }

    if lines.is_empty() {
        lines.push(Line::styled(" No applications found in this scan", t.dim()));
        lines.push(Line::styled(" c shows sources and limits", t.dim()));
    }

    f.render_widget(Paragraph::new(lines), area);
}

pub(super) fn hints(app: &App) -> Vec<Hint> {
    if app.phase.scanning() {
        return vec![hint("Ctrl+C cancel rescan").essential(), hint("Esc back")];
    }

    let back = hint("Esc back").compact("Esc").essential();
    let bound = app
        .applications
        .current()
        .is_some_and(|row| row.entry.is_some());

    let enter = if bound {
        "Enter reveal"
    } else {
        "Enter explain"
    };

    match app.applications.page {
        Page::List if app.applications.current().is_none() => {
            vec![hint("c coverage"), hint("r rescan"), hint("? help"), back]
        }
        Page::List => vec![
            hint("↑↓ move").compact("↑↓"),
            hint("i Details").compact("i info").essential(),
            hint("C Caches").essential(),
            hint(enter).compact("Enter").essential(),
            hint("S reverse").compact("S sort"),
            hint("c coverage").secondary(),
            hint("r rescan").secondary(),
            hint("? help").compact("?").essential(),
            back,
        ],
        Page::Details | Page::Caches => {
            let caches = app.applications.page == Page::Caches;
            let mut keys = vec![footer::scroll()];

            if !caches {
                keys.push(hint("C Caches").essential());
            }

            if (caches && app.applications.cache_entry().is_some()) || (!caches && bound) {
                keys.push(hint("Enter reveal").compact("Enter").essential());
            }

            if !caches || app.applications.multiple_cache_sources() {
                keys.push(hint("[ ] sources").compact("[ ]"));
            }

            keys.extend([hint("? help").compact("?"), back]);
            keys
        }
        _ => vec![footer::scroll(), hint("PgUp/PgDn page"), back],
    }
}
