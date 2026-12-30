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
        Page::Directory | Page::Location { .. } => {
            let path = text::display(chooser.input.as_bytes());
            let tail = text::fit_left(&path, w - 4);

            let title = match &chooser.page {
                Page::Location { files: true, .. } => " Files · directory of application files",
                Page::Location { locations, .. }
                    if locations.platform == crate::platform::Platform::Linux =>
                {
                    " Desktop · add lower priority directory"
                }
                Page::Location { .. } => " Bundles · add application directory",
                _ => " Directory · absolute path, ~ or ~/…",
            };

            lines.extend([
                Line::default(),
                Line::styled(title, t.plain()),
                Line::styled(format!(" › {tail}▏"), t.accent()),
                if chooser.page == Page::Directory {
                    Line::default()
                } else {
                    Line::styled(" Absolute path, ~ or ~/…", t.dim())
                },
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
            let applications = proposal.locations();

            if let Some(locations) = applications {
                let toggle = if locations.cache.is_some() {
                    "[x]"
                } else {
                    "[ ]"
                };

                let cost = " Scans full trees · can take time";

                let detail = if w < 76 {
                    ""
                } else if locations.platform == crate::platform::Platform::Linux {
                    " · Desktop in priority order · f add files"
                } else {
                    " · Direct .app folders · XML plists only"
                };

                lines[0] = Line::styled(format!(" C {toggle} Include caches"), t.badge());
                lines[1] = Line::styled(format!("{cost}{detail}"), t.plain());
            }

            lines.push(Line::styled(
                format!(" {heading} · {title}"),
                if *revised { t.warn() } else { t.accent() },
            ));
            let page = Chooser::height(app.size);

            if rows.is_empty() && applications.is_some() {
                lines.push(Line::styled(" a adds a source directory", t.dim()));
            } else if rows.is_empty() {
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

            let action = if applications.is_some_and(|l| !l.can_scan()) {
                "Unavailable"
            } else if rows.is_empty() {
                "Resolve"
            } else {
                "Scan"
            };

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
            if let Some(locations) = applications {
                let status = if let Some(note) = &chooser.note {
                    format!(" {note}")
                } else if locations.truncated {
                    " Too many or invalid paths · x reset".into()
                } else if locations.sources == 0 {
                    " Add a source with a before scanning".into()
                } else if rows.len() > page {
                    format!(" ↑↓ {top} above · {remaining} below · Enter confirm")
                } else if locations.platform == crate::platform::Platform::Linux
                    && locations.files().is_empty()
                {
                    " No files chosen · targets unresolved".into()
                } else {
                    " Enter confirm · direct sources only".into()
                };

                lines.push(Line::styled(status, t.dim()));
                let mut keys = vec![hint("a add source").compact("a add")];

                if locations.platform == crate::platform::Platform::Linux {
                    keys.push(hint("f add files").compact("f files"));
                }

                keys.extend([
                    hint("- remove last").compact("- last"),
                    hint("x reset"),
                    hint("Esc back").compact("Esc"),
                ]);
                keys
            } else if rows.len() > page {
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
