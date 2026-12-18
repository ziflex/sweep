//! The artifacts view: classified storage as groups, as artifact roots and
//! as the places where unclassified storage sits. Rows and figures are
//! precomputed ([`crate::tui::app::ArtifactsState`], the analysis); drawing
//! reads them and nothing else.

use super::Theme;
use super::explorer::sel_mark;
use crate::classify::{Confidence, GroupKey};
use crate::tui::app::{AnalysisState, App, ArtMode, ArtRow};
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::tui::app::acc_measure as acc_value;

fn conf_short(c: Confidence) -> &'static str {
    match c {
        Confidence::Recognized => "recognized",
        Confidence::Inferred => "inferred",
        Confidence::Ambiguous => "ambiguous",
    }
}

fn notice(
    f: &mut Frame<'_>,
    t: Theme,
    context: Rect,
    body: Rect,
    ctx: String,
    msg: &str,
    failed: bool,
) {
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            t.bold(),
        )),
        context,
    );
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&format!(" {msg}"), body.width as usize).into_owned(),
            if t.retro() && failed {
                t.error()
            } else {
                t.dim()
            },
        )),
        body,
    );
}

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let Some(d) = app.data.as_ref() else { return };
    if app.provisional() {
        return notice(
            f,
            t,
            context,
            body,
            " Artifacts".into(),
            "Labels and groups need a fresh scan.",
            false,
        );
    }
    let an = match &d.analysis {
        AnalysisState::Ready(a) => a.clone(),
        AnalysisState::Pending(_) => {
            return notice(
                f,
                t,
                context,
                body,
                " Artifacts".into(),
                "classifying the scan… (the other views work meanwhile)",
                false,
            );
        }
        AnalysisState::Failed(e) => {
            return notice(
                f,
                t,
                context,
                body,
                " Artifacts · classification failed".into(),
                &format!("{e}; the other views are not affected"),
                true,
            );
        }
    };
    let w = body.width as usize;
    let st = &app.artifacts;
    let m = app.measure;
    let res = &d.result;
    let total = m.of(res.totals());
    let lower = !res.totals().complete() || res.info().interrupted;
    let ctx = match st.mode {
        ArtMode::Groups => format!(
            " Storage by {} · {} · each entry's own bytes in exactly one group{}",
            st.group_by.as_str(),
            m.label(),
            if lower {
                " · ≥ minimum (unread parts)"
            } else {
                ""
            }
        ),
        ArtMode::Roots => format!(
            " {} · {} sources · {} attributed{} · subtree sizes overlap · * tool home or project (other contents)",
            st.focus
                .map_or("all".to_string(), |f| text::display(f.label().as_bytes())),
            st.rows.len(),
            m.label(),
            match st.focus {
                Some(GroupKey::Confidence(c)) => format!(
                    " at {} (a root's own confidence can differ: its contents inherit at most inferred)",
                    c.as_str()
                ),
                _ => String::new(),
            }
        ),
        ArtMode::Unclassified => format!(
            " Where unclassified storage sits · {} locations · rows nest, they are not a partition",
            st.rows.len()
        ),
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            text::fit(&ctx, context.width as usize).into_owned(),
            t.bold(),
        )),
        context,
    );
    let hdr = match st.mode {
        ArtMode::Groups => format!(
            "  {} {} {} {}",
            text::rpad("Size", 11),
            text::rpad("%", 6),
            text::rpad("Sources", 9),
            "Group"
        ),
        ArtMode::Roots => format!(
            "  {} {} {} {} {}",
            text::rpad("Attributed", 11),
            text::rpad("Subtree", 11),
            text::pad("Root conf.", 10),
            text::pad("Ecosystem/kind", 18),
            "Path"
        ),
        ArtMode::Unclassified => format!(
            "  {} {} {}",
            text::rpad("Unclassified", 12),
            text::rpad("Total", 11),
            "Location"
        ),
    };
    f.render_widget(
        Paragraph::new(Span::styled(text::fit(&hdr, w).into_owned(), t.dim())),
        Rect::new(body.x, body.y, body.width, 1),
    );
    let list = Rect::new(
        body.x,
        body.y + 1,
        body.width,
        body.height.saturating_sub(1),
    );
    if st.rows.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(" (nothing to list)", t.dim())),
            list,
        );
        return;
    }
    let c = st.cursor;
    let end = (c.offset + list.height as usize).min(st.rows.len());
    let lines: Vec<Line<'static>> = st.rows[c.offset.min(end)..end]
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let styles = t.row(c.offset + i == c.index);
            let line = row_line(app, &an, &styles, (c.offset + i, *row), total, w);
            styles.finish(line, w)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), list);
}

fn row_line(
    app: &App,
    an: &crate::classify::Analysis,
    styles: &super::theme::Row,
    (idx, row): (usize, ArtRow),
    total: u64,
    w: usize,
) -> Line<'static> {
    let t = app.theme;
    let m = app.measure;
    let st = &app.artifacts;
    match row {
        ArtRow::Group(i) => {
            let g = &st.groups[i];
            let v = acc_value(m, &g.exclusive);
            let label = text::display(g.label.as_bytes());
            let rest = w.saturating_sub(2 + 11 + 1 + 6 + 1 + 9 + 1).max(4);
            Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&text::size(v, g.exclusive.lower_bound()), 11)
                    ),
                    t.plain(),
                ),
                Span::styled(
                    format!("{} ", text::rpad(&text::percent(v, total), 6)),
                    styles.secondary,
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&crate::report::format_ucount(g.contributors), 9)
                    ),
                    styles.secondary,
                ),
                Span::styled(text::fit(&label, rest).into_owned(), t.bold()),
            ])
        }
        ArtRow::Unclassified => {
            let u = an.summary.unclassified();
            let v = acc_value(m, u);
            Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!("{} ", text::rpad(&text::size(v, u.lower_bound()), 11)),
                    t.plain(),
                ),
                Span::styled(
                    format!("{} ", text::rpad(&text::percent(v, total), 6)),
                    styles.secondary,
                ),
                Span::styled(format!("{} ", text::rpad("", 9)), styles.secondary),
                Span::styled(
                    text::fit(
                        "unclassified: no label describes it",
                        w.saturating_sub(31).max(4),
                    )
                    .into_owned(),
                    styles.secondary,
                ),
            ])
        }
        ArtRow::Root(i) => {
            let r = &an.summary.artifacts()[i as usize];
            let rule = r.rule.rule();
            let v = m.of(&r.inclusive);
            let attributed = st.attributed.get(idx).copied().unwrap_or(r.exclusive);
            let av = acc_value(m, &attributed);
            let path = app
                .result()
                .map(|res| {
                    let mut p = Vec::new();
                    res.node(r.node).path_bytes(&mut p);
                    text::display_path(&p, &app.home)
                })
                .unwrap_or_default();
            let nw = w
                .saturating_sub(2 + 11 + 1 + 11 + 1 + 10 + 1 + 18 + 1)
                .max(4);
            Line::from(vec![
                Span::styled(sel_mark(app, r.node).to_string(), styles.mark),
                Span::styled(
                    if r.inclusive.complete() { " " } else { "!" }.to_string(),
                    styles.warning,
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&text::size(av, attributed.lower_bound()), 11)
                    ),
                    t.plain(),
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&text::size(v, !r.inclusive.complete()), 11)
                    ),
                    styles.secondary,
                ),
                Span::styled(
                    format!("{} ", text::pad(conf_short(r.confidence), 10)),
                    styles.secondary,
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::pad(
                            &text::fit(
                                &format!(
                                    "{}/{}{}",
                                    rule.ecosystem.as_str(),
                                    rule.kind.as_str(),
                                    // A structural provider (tool home, project
                                    // root) labels what nothing more specific
                                    // describes.
                                    if rule.kind.is_structural() { "*" } else { "" }
                                ),
                                18
                            ),
                            18
                        )
                    ),
                    t.plain(),
                ),
                Span::styled(text::fit_left(&path, nw).into_owned(), t.plain()),
            ])
        }
        ArtRow::Dir(i) => {
            let u = &an.unclassified[i as usize];
            let path = app
                .result()
                .map(|res| {
                    let mut p = Vec::new();
                    res.node(u.node).path_bytes(&mut p);
                    text::display_path(&p, &app.home)
                })
                .unwrap_or_default();
            let incomplete = !u.inclusive.complete();
            let nw = w.saturating_sub(2 + 12 + 1 + 11 + 1).max(4);
            Line::from(vec![
                Span::styled(sel_mark(app, u.node).to_string(), styles.mark),
                Span::styled(
                    if incomplete { "!" } else { " " }.to_string(),
                    styles.warning,
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&text::size(u.unclassified_allocated, incomplete), 12)
                    ),
                    t.plain(),
                ),
                Span::styled(
                    format!(
                        "{} ",
                        text::rpad(&text::size(m.of(&u.inclusive), incomplete), 11)
                    ),
                    styles.secondary,
                ),
                Span::styled(text::fit_left(&path, nw).into_owned(), t.plain()),
            ])
        }
    }
}
