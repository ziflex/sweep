//! Entry details: everything the scan recorded about one entry. Metadata
//! that was not reported is shown as "unavailable", never as zero.

use super::{Theme, centered};
use crate::report::{format_bytes, format_ucount, units};
use crate::storage::NodeId;
use crate::tui::app::{App, state_label};
use crate::tui::state::kind_label;
use crate::tui::text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

fn time(ns: i64, now: i64) -> String {
    if ns == 0 {
        "unavailable".into()
    } else {
        format!("{} ({})", units::rfc3339_utc(ns), text::age(ns, now))
    }
}

/// `(label, value)` pairs for `id`.
pub fn fields(app: &App, id: NodeId) -> Vec<(&'static str, String)> {
    let Some(res) = app.result() else {
        return Vec::new();
    };
    let n = res.node(id);
    let st = n.stats();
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
    v.push(("State", state_label(n.state()).to_string()));
    if n.is_dir() || n.child_count() > 0 {
        v.push(("Allocated", text::size(st.allocated, lb)));
        v.push(("Logical", text::size(st.logical, lb)));
        v.push(("Unique (scan)", text::size(st.unique, lb)));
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
            if n.counted() {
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
        if !n.is_dir() {
            v.push(("Hard links", n.nlink().to_string()));
        }
        v.push(("Mode", format!("{:o}", n.mode())));
        v.push(("Modified", time(n.mtime_ns(), app.now_ns)));
        v.push(("Accessed", time(n.atime_ns(), app.now_ns)));
        v.push(("Changed", time(n.ctime_ns(), app.now_ns)));
        v.push(("Created", time(n.btime_ns(), app.now_ns)));
    } else {
        v.push(("Identity", "unavailable".into()));
        v.push(("Times", "unavailable".into()));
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

fn lines(app: &App, t: Theme, id: NodeId) -> Vec<Line<'static>> {
    fields(app, id)
        .into_iter()
        .map(|(k, v)| {
            let style = if k == "Error" {
                t.error()
            } else if k == "Warning" {
                t.warn()
            } else {
                t.plain()
            };
            Line::from(vec![
                Span::styled(format!("{k:<15}"), t.dim()),
                Span::styled(v, style),
            ])
        })
        .collect()
}

pub(super) fn render_panel(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, id: NodeId) {
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(lines(app, t, id))
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(" Details (i) ")),
        area,
    );
}

pub(super) fn render_modal(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, id: NodeId) {
    let r = centered(
        area,
        area.width.saturating_sub(4).max(20),
        area.height.saturating_sub(2),
    );
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines(app, t, id))
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(" Details · Esc closes ")),
        r,
    );
}
