//! Scope changes use the whole small screen. The counts and buttons stay
//! fixed while the proposed locations scroll independently.

use super::{App, Theme, centered, footer, hint, overview, text};
use crate::tui::scope::{Chooser, Page};
use ratatui::Frame;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub(super) fn render(f: &mut Frame<'_>, app: &App, chooser: &Chooser) {
    let Some(data) = &app.data else { return };
    let t = app.theme;
    let height = f.area().height;
    let area = centered(f.area(), 100, height);
    let w = usize::from(area.width);
    let mut lines = vec![
        Line::styled(" Change scope ", t.badge()),
        Line::styled(
            format!(" Active · {}", overview::active_scope(data)),
            t.bold(),
        ),
    ];

    let keys = match &chooser.page {
        Page::Menu => {
            lines.push(Line::default());

            for &choice in app.scope_choices() {
                let selected = chooser.choice == choice;
                let prefix = if selected { " › " } else { "   " };
                let label = format!("{prefix}{}", choice.label());
                lines.push(Line::styled(
                    label,
                    if selected { t.accent() } else { t.plain() },
                ));
            }

            lines.resize(8, Line::default());
            lines.push(note(chooser, t));
            vec![hint("↑↓/jk move"), hint("Enter preview"), hint("Esc back")]
        }
        Page::Directory => {
            let path = text::display(chooser.input.as_bytes());
            let tail = text::fit_left(&path, w - 4);
            lines.extend([
                Line::default(),
                Line::styled(" Directory · absolute path, ~ or ~/…", t.plain()),
                Line::styled(format!(" › {tail}▏"), t.accent()),
                Line::default(),
                Line::styled(" Final symlinks are not followed.", t.dim()),
                Line::default(),
                note(chooser, t),
            ]);
            vec![
                hint("Ctrl+U clear"),
                hint("Enter preview"),
                hint("Esc back"),
            ]
        }
        Page::Preview {
            proposal,
            rows,
            top,
            scan,
            revised,
        } => {
            let heading = if *revised {
                "Locations changed"
            } else {
                "Preview"
            };

            let title = proposal.title();
            lines.push(Line::styled(
                format!(" {heading} · {title}"),
                if *revised { t.warn() } else { t.accent() },
            ));
            let page = Chooser::height(app.size);

            if rows.is_empty() {
                lines.push(Line::styled(" Resolve locations before scanning.", t.dim()));
            } else {
                for row in rows.iter().skip(*top).take(page) {
                    lines.push(Line::raw(format!(" {row}")));
                }
            }

            lines.resize(height as usize - 4, Line::default());
            let marks = app.selection.set.len();
            let review = app.review.selected();
            let count = if marks == 1 { "mark" } else { "marks" };

            let units = if review == 1 {
                "selection"
            } else {
                "selections"
            };

            let warning = format!(" Clears {marks} {count} · {review} Review {units}");

            let warning = if text::width(&warning) > w {
                format!(" Clear · {marks} marks · Review {review}")
            } else {
                warning
            };

            lines.push(Line::styled(
                warning,
                if marks + review > 0 {
                    t.warn()
                } else {
                    t.dim()
                },
            ));

            let action = if rows.is_empty() { "Resolve" } else { "Scan" };

            let button = |label: &str, focused| {
                if focused {
                    Span::styled(format!("[{label}]"), t.badge())
                } else {
                    Span::styled(format!(" {label} "), t.plain())
                }
            };

            lines.push(Line::from(vec![
                Span::raw(" "),
                button("Cancel", !scan),
                Span::raw("  "),
                button(action, *scan),
                Span::styled("   ←/→ choose", t.dim()),
            ]));

            let remaining = rows.len().saturating_sub(*top + page);
            if rows.len() > page {
                let status = format!(" {top} above · {remaining} below");
                lines.push(Line::styled(status, t.dim()));
                vec![footer::scroll(), hint("Enter confirm"), hint("Esc back")]
            } else {
                lines.push(Line::styled(
                    " Only a successful change clears them.",
                    t.dim(),
                ));
                vec![hint("Tab choose"), hint("Enter confirm"), hint("Esc back")]
            }
        }
    };

    lines.resize(usize::from(height - 1), Line::default());
    lines.push(footer::line(t, &keys, w));
    f.render_widget(Paragraph::new(lines), area);
}

fn note(chooser: &Chooser, t: Theme) -> Line<'static> {
    chooser.note.as_ref().map_or_else(Line::default, |note| {
        Line::styled(format!(" {note}"), t.warn())
    })
}
