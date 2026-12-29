//! Entry details: everything the scan recorded about one entry. Metadata
//! that was not reported is shown as "unavailable", never as zero.

use super::{Theme, centered};
use crate::report::{format_bytes, format_ucount, units};
use crate::storage::NodeId;
use crate::tui::app::{App, Mode, state_label};
use crate::tui::state::kind_label;
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

fn time(ns: i64, now: i128) -> String {
    if ns == 0 {
        "unavailable".into()
    } else {
        format!("{} ({})", units::rfc3339_utc(ns), text::age(ns, now))
    }
}

/// What the classification says about `id` and why. Reads only the
/// precomputed index; nothing here says what may be removed.
fn classification_fields(app: &App, id: NodeId) -> Vec<(&'static str, String)> {
    use crate::classify::Via;
    use crate::tui::app::AnalysisState;
    let Some(d) = app.data.as_ref() else {
        return Vec::new();
    };
    if app.provisional() {
        return vec![("Label", "pending a fresh scan".into())];
    }
    let an = match &d.analysis {
        AnalysisState::Ready(a) => a,
        AnalysisState::Pending(_) => return vec![("Label", "classifying…".into())],
        AnalysisState::Failed(e) => return vec![("Label", format!("unavailable: {e}"))],
    };
    let res = &d.result;
    let eff = match an.classification.effective(res, id) {
        Ok(eff) => eff,
        Err(e) => return vec![("Label", format!("unavailable: {e}"))],
    };
    let Some(p) = eff.primary else {
        return vec![("Label", "none: no rule describes this entry".into())];
    };
    let describe = |e: &crate::classify::Evidence| -> String {
        let outside = match e.provenance {
            crate::classify::Provenance::Observed => "",
            crate::classify::Provenance::AnchorOutside => {
                " · its registered anchor lies outside the scan"
            }
            crate::classify::Provenance::Outside => {
                " · inside a registered location that lies outside the scan"
            }
        };
        let via = match e.via {
            Via::Direct => "matched this entry".to_string(),
            Via::Inherited { from, distance } => {
                let mut b = Vec::new();
                res.node(from).path_bytes(&mut b);
                format!(
                    "inherited from {} ({} level{} up)",
                    text::display_path(&b, &app.home),
                    distance,
                    if distance == 1 { "" } else { "s" }
                )
            }
        };
        format!("{via}{outside}")
    };
    let r = p.rule();
    let mut v = vec![
        ("Label", r.label.to_string()),
        (
            "Role",
            format!("{} · {}", r.ecosystem.label(), r.kind.label()),
        ),
        ("Confidence", p.confidence.as_str().to_string()),
        (
            "Evidence",
            format!(
                "{} · rule {} · source {}",
                p.basis().as_str(),
                r.id,
                r.source
            ),
        ),
        ("Provenance", describe(&p)),
    ];
    for e in &eff.also {
        let x = e.rule();
        v.push((
            "Also",
            format!(
                "{} · {}/{} · {} · {} · rule {}",
                x.label,
                x.ecosystem.as_str(),
                x.kind.as_str(),
                e.confidence.as_str(),
                describe(e),
                x.id
            ),
        ));
    }
    v
}

/// `(label, value)` pairs for `id`.
pub fn fields(app: &App, id: NodeId) -> Vec<(&'static str, String)> {
    let Some(d) = &app.data else {
        return Vec::new();
    };
    let res = &d.result;
    let n = res.node(id);
    let st = d.projection.stats(&n);
    let lb = !st.complete();
    let mut path = Vec::new();
    n.path_bytes(&mut path);
    let mut v: Vec<(&'static str, String)> = vec![("Path", text::display(&path))];
    // Names that render alike can differ in bytes (NFC "é" vs NFD "e"+U+0301
    // are distinct entries on APFS); the raw bytes tell them apart.
    let name = n.name().as_encoded_bytes();
    if !name.is_ascii() {
        v.push(("Name bytes", name.escape_ascii().to_string()));
    }
    v.push(("Type", kind_label(n.kind()).to_string()));
    v.push((
        if app.provisional() {
            "Previous scan"
        } else {
            "State"
        },
        state_label(n.state()).to_string(),
    ));
    if let Some(status) = d.projection.status(id) {
        v.push(("Last Sweep", format!("{status} · current presence unknown")));
    }
    v.extend(classification_fields(app, id));
    if n.state().skipped() {
        // Policy-skipped entries contribute nothing: no size is shown as
        // if it had been measured.
        v.push((
            "Size",
            "not measured (skipped by policy; not counted in any total)".into(),
        ));
    } else if !app.sizes_visible() || d.projection.unknown(Some(id)) {
        v.push(("Size", "unavailable until refreshed".into()));
    } else if n.is_dir() || n.child_count() > 0 {
        v.push(("Allocated", text::size(st.allocated, lb)));
        v.push(("Logical", text::size(st.logical, lb)));
        v.push((
            "Unique (scan)",
            if d.projection.unique_pending() {
                "pending".into()
            } else {
                text::size(st.unique, lb)
            },
        ));
        v.push(("Contains", {
            let parts: Vec<String> = [
                (st.files, "file", "files"),
                (st.dirs, "dir", "dirs"),
                (st.symlinks, "symlink", "symlinks"),
                (st.others, "other", "other"),
            ]
            .iter()
            .filter(|(n, _, _)| *n > 0)
            .map(|(n, one, many)| {
                format!("{} {}", format_ucount(*n), if *n == 1 { one } else { many })
            })
            .collect();
            if parts.is_empty() {
                "nothing".to_string()
            } else {
                parts.join(" · ")
            }
        }));
        if st.unreadable + st.not_scanned + st.skipped > 0 {
            v.push((
                "Not counted",
                format!(
                    "{} unreadable · {} not scanned · {} skipped by policy",
                    format_ucount(st.unreadable),
                    format_ucount(st.not_scanned),
                    format_ucount(st.skipped)
                ),
            ));
        }
        v.push((
            "Complete",
            if lb {
                "no: totals are lower bounds".into()
            } else {
                "yes".into()
            },
        ));
        v.push(("Own allocation", format_bytes(n.allocated())));
    } else if n.has_meta() {
        v.push(("Allocated", format_bytes(n.allocated())));
        v.push(("Logical", format_bytes(n.logical())));
        v.push((
            "Unique (scan)",
            if d.projection.unique_pending() {
                "pending".into()
            } else if n.counted() {
                format!(
                    "{} (this path owns the allocation)",
                    format_bytes(n.allocated())
                )
            } else {
                "0 B (allocation attributed to another path)".into()
            },
        ));
    } else {
        v.push(("Size", "unavailable (metadata could not be read)".into()));
    }
    if n.has_meta() {
        let fid = n.file_id();
        v.push(("Device", fid.dev.to_string()));
        v.push(("Inode", fid.ino.to_string()));
        if !n.is_dir() && !app.provisional() {
            v.push(("Hard links", n.nlink().to_string()));
        }
        v.push(("Mode", format!("{:o}", n.mode())));
        let reference = crate::report::age::timestamp_ns(d.result.info().started);
        v.push(("Modified", time(n.mtime_ns(), reference)));
        v.push(("Accessed", time(n.atime_ns(), reference)));
        v.push(("Changed", time(n.ctime_ns(), reference)));
        v.push(("Created", time(n.btime_ns(), reference)));
    } else {
        v.push(("Identity", "unavailable".into()));
        v.push(("Times", "unavailable".into()));
    }

    if n.is_dir() {
        v.push((
            "Directory time",
            "Own modification time only. Editing a nested file can leave this unchanged.".into(),
        ));
    }

    if app.needs_tree(app.view) {
        v.extend(tree_fields(app, id));
    }

    if n.mount_point() {
        v.push(("Mount point", "yes".into()));
    }
    if let Some(a) = app.selected_ancestor(id) {
        let mut p = Vec::new();
        res.node(a).path_bytes(&mut p);
        v.push((
            "Selection",
            format!("included via {}", text::display_path(&p, &app.home)),
        ));
    } else if app.is_selected(id) {
        v.push(("Selection", "selected".into()));
    } else if let Some(count) = app.partial_selection(id) {
        v.push(("Selection", format!("{count} selected inside")));
    }
    let issues = n.issues();
    if issues.is_empty() {
        if st.warnings + st.errors > 0 {
            v.push((
                "Below",
                format!(
                    "{} errors · {} warnings in this subtree",
                    format_ucount(st.errors),
                    format_ucount(st.warnings)
                ),
            ));
        }
    } else {
        for i in issues {
            v.push((
                if i.warning { "Warning" } else { "Error" },
                format!(
                    "{}: {} ({})",
                    i.op.as_str(),
                    i.message(),
                    i.class().as_str()
                ),
            ));
        }
    }
    v
}

fn tree_fields(app: &App, id: NodeId) -> Vec<(&'static str, String)> {
    use crate::report::TreeStatus;

    let Some(tree) = app.tree_time(id) else {
        return vec![(
            "Tree modified",
            app.tree_notice().unwrap_or("unavailable").into(),
        )];
    };

    let source = if app.view == crate::tui::View::Search {
        app.search.age.source()
    } else {
        app.filter.age.source()
    };

    let mut fields = vec![("Age source", source.label().into())];

    if let Some(node) = tree.contributor {
        let reference = app
            .result()
            .map_or(0, |r| crate::report::age::timestamp_ns(r.info().started));
        fields.push((
            "Tree modified",
            format!(
                "{} · {}",
                tree.status.label(),
                time(node.mtime_ns(), reference)
            ),
        ));

        let path = if node.id() == id && node.is_dir() {
            "this directory".into()
        } else {
            let mut path = Vec::new();
            node.path_bytes(&mut path);
            text::display(&path)
        };

        fields.push(("Contributor", path));
    } else {
        fields.push(("Tree modified", "unknown".into()));
    }

    let coverage = match tree.status {
        TreeStatus::Known => "Latest modification on this entry or a scanned descendant.",
        TreeStatus::Partial => {
            "Latest observed modification only. Missing times, unread or skipped entries may hide a newer change."
        }
        TreeStatus::Unknown => "No usable modification time was observed in this tree.",
    };

    fields.push(("Time coverage", coverage.into()));
    fields.push((
        "Meaning",
        "Modification times cannot establish last access, use or whether to delete.".into(),
    ));
    fields
}

/// Width of the label column.
const LABEL: usize = 15;

/// Breaks `s` into pieces of at most `width` display columns, preferring a
/// break after `/`, space or `·` in the second half of a piece; a wide
/// character is never split.
pub fn wrap(s: &str, width: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthChar;
    let width = width.max(1);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    // (byte index after a break opportunity in `cur`, its column)
    let mut brk: Option<(usize, usize)> = None;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if cur_w + cw > width && !cur.is_empty() {
            match brk {
                Some((i, col)) if col * 2 >= width && i < cur.len() => {
                    let rest = cur.split_off(i);
                    out.push(std::mem::replace(&mut cur, rest));
                    cur_w -= col;
                }
                _ => {
                    out.push(std::mem::take(&mut cur));
                    cur_w = 0;
                }
            }
            brk = None;
        }
        cur.push(c);
        cur_w += cw;
        if matches!(c, '/' | ' ' | '·') {
            brk = Some((cur.len(), cur_w));
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

/// The details of `id` as display lines of at most `width` columns: the
/// label column, then the value wrapped with a hanging indent (on very
/// narrow areas, the value goes below its label).
pub fn wrapped(app: &App, t: Theme, id: NodeId, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for (k, v) in fields(app, id) {
        let style = if k == "Error" {
            t.error()
        } else if k == "Warning" {
            t.warn()
        } else {
            t.plain()
        };
        if width >= LABEL + 8 {
            for (i, piece) in wrap(&v, width - LABEL).into_iter().enumerate() {
                let label = if i == 0 {
                    format!("{k:<LABEL$}")
                } else {
                    " ".repeat(LABEL)
                };
                out.push(Line::from(vec![
                    Span::styled(label, t.dim()),
                    Span::styled(piece, style),
                ]));
            }
        } else {
            out.push(Line::from(Span::styled(k.to_string(), t.dim())));
            for piece in wrap(&v, width.saturating_sub(2)) {
                out.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(piece, style),
                ]));
            }
        }
    }
    out
}

/// The details modal's rectangle on a `w`×`h` screen.
pub fn modal_rect(w: u16, h: u16) -> Rect {
    let area = super::footer::layout(Rect::new(0, 0, w, h)).content;
    centered(area, w.saturating_sub(4).max(20), area.height)
}

fn text_size(outer: Rect) -> (usize, usize) {
    let inner = outer.inner(Margin::new(1, 1));
    (usize::from(inner.width), usize::from(inner.height))
}

/// Inner text size `(width, height)` of the details view currently shown
/// (modal or panel), if any.
pub fn viewport(app: &App) -> Option<(usize, usize)> {
    let (w, h) = app.size;
    if w < super::MIN_WIDTH || h < super::MIN_HEIGHT || app.data.is_none() {
        return None;
    }

    let r = if matches!(app.mode, Mode::Details) {
        modal_rect(w, h)
    } else {
        let body = super::body_rect(Rect::new(0, 0, w, h));
        super::list_layout(app, app.view, body).panel?
    };

    Some(text_size(r))
}

/// Number of display lines of the details of `id` in the current viewport.
pub fn line_count(app: &App, id: NodeId) -> Option<(usize, usize)> {
    let (w, h) = viewport(app)?;
    Some((wrapped(app, app.theme, id, w).len(), h))
}

fn render(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    r: Rect,
    id: NodeId,
    modal: bool,
) -> Option<String> {
    let (w, h) = text_size(r);
    let all = wrapped(app, t, id, w);
    let max = all.len().saturating_sub(h);
    let top = app.details_scroll.min(max);
    let below = all.len().saturating_sub(top + h);
    let focused = modal || app.details_focus;
    let mut counts = String::new();
    if top > 0 {
        counts.push_str(&format!("↑{top} "));
    }
    if below > 0 {
        counts.push_str(&format!("↓{below} more "));
    }
    let block = Block::bordered().title(" Details ");
    let block = if focused && !modal {
        block.border_style(if t.retro() { t.accent() } else { t.mark() })
    } else {
        block
    };
    let lines: Vec<Line<'static>> = all.into_iter().skip(top).take(h).collect();
    t.clear(f, r);
    f.render_widget(Paragraph::new(lines).block(block), r);
    (!counts.is_empty()).then(|| counts.trim_end().to_owned())
}

pub(super) fn render_panel(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    area: Rect,
    id: NodeId,
) -> Option<String> {
    render(f, app, t, area, id, false)
}

pub(super) fn render_modal(
    f: &mut Frame<'_>,
    app: &App,
    t: Theme,
    area: Rect,
    id: NodeId,
) -> Option<String> {
    let r = modal_rect(area.width, area.height);
    let r = Rect::new(area.x + r.x, area.y + r.y, r.width, r.height);
    render(f, app, t, r, id, true)
}

#[cfg(test)]
mod tests {
    use super::wrap;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn wrap_respects_width_and_never_splits_wide_characters() {
        for w in [1usize, 2, 3, 7, 19, 40] {
            for s in [
                "/r/very-long-directory-name/深い階層のディレクトリ/ファイル.bin",
                "open: permission denied (EACCES) · access",
                "",
                "é\u{301}e\u{301}",
            ] {
                let pieces = wrap(s, w);
                assert_eq!(pieces.concat(), s, "nothing lost or reordered");
                for p in &pieces {
                    assert!(p.width() <= w.max(2), "{p:?} wider than {w}");
                }
            }
        }
        // Prefers a break after '/' in the second half of the line.
        assert_eq!(wrap("/abc/defgh/ij", 8), ["/abc/", "defgh/ij"]);
    }
}
