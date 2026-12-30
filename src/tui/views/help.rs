//! Keyboard reference and the meaning of the measurements.

use super::{App, Mode, Theme, View, centered, details, overview, text};
use crate::platform::Platform;
use crate::report;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

/// The key map (also documented in docs/tui.md).
pub const KEYS: &[(&str, &str)] = &[
    ("q", "quit (close dialogs first)"),
    ("Esc", "back or close dialog"),
    ("O", "Change scope · preview before scanning"),
    ("↑/k ↓/j", "move"),
    ("PgUp PgDn ^U ^D", "page"),
    ("Home/g End/G", "first / last"),
    (
        "Enter → l",
        "open directory · go to an entry's location · details of a file",
    ),
    (
        "← h Backspace",
        "parent directory (from a top-level location: overview)",
    ),
    ("[ ]", "previous / next requested location"),
    (
        "O → Applications…",
        "compare copies · A reopens the list · ? for controls",
    ),
    (
        "e",
        "scan Diagnostics · Enter lists a cause · f filters by requested root",
    ),
    (
        "In issues",
        "i shows the full record · Enter reveals its location · Esc goes back",
    ),
    (
        "Tab Shift+Tab 1-7",
        "views: overview, explorer, largest files, selection, search, artifacts, review",
    ),
    ("m", "measure: allocated → logical → unique"),
    (
        "s / S",
        "sort by size, name, modified, tree modified, entries or type / reverse · Largest Files skips tree modified",
    ),
    ("/", "filter the current list by name (live)"),
    (
        "f / c",
        "Explorer filters (size, type, dotfiles, incomplete, labels, age) / clear all · Search age / clear age",
    ),
    (
        "F",
        "search the whole scan (^T type, ^N name/path, >100MB minimum size)",
    ),
    (
        "Age fields",
        "↑↓ move · ← Entry or → Tree · Enter applies source and bounds · Esc discards · ^U clears a field",
    ),
    (
        "Age range",
        "Strictly older or newer at scan start · positive 2h, 3d or 1w · days are 24h and weeks 7d · older duration must be shorter",
    ),
    ("t", "largest files: size threshold"),
    (
        "g / u",
        "artifacts view: change the grouping / where unclassified storage sits (Enter opens a group, Esc goes back)",
    ),
    (
        "Space",
        "mark ordinary entries · - removes marks in Selection",
    ),
    (
        "W",
        "Sweep selected entries · review before permanent deletion (outside Review)",
    ),
    (
        "s when blocked",
        "review remaining · keep sockets, read-only subtrees and their parents",
    ),
    ("V", "last Sweep report · Enter/Esc back · 1 Overview"),
    (
        "In report",
        "1 or Enter opens Overview immediately · Esc back · q quit",
    ),
    (
        "x / r",
        "stop refresh (also Ctrl+C) / retry the same scan after a stop or failure",
    ),
    (
        "x / Ctrl+C",
        "cancel active Sweep · Ctrl+C while cancelling quits",
    ),
    (
        "During refresh",
        "edit unfinished marks · sizes are estimates · W needs a fresh scan",
    ),
    ("U", "clear the selection (asks first)"),
    (
        "i",
        "details of the highlighted entry (panel on wide terminals)",
    ),
    (
        "I",
        "focus the details to scroll them (↑↓ PgUp PgDn g G); Esc returns to the list",
    ),
    (
        "D",
        "selection view: entries the last rescan dropped, and why",
    ),
    (
        "r / R",
        "rescan the same locations / highlighted directory · either selection prompts",
    ),
    (
        "Ctrl+C",
        "stop a scan (initial: partial result; rescan: keep original); again, or idle: quit",
    ),
    (
        "7 / p",
        "Review potential Cargo units / inspect highlighted artifact",
    ),
    (
        "Space / A",
        "Review: select one / all matching potential units, including offscreen",
    ),
    (
        "V summary",
        "Review the full selection, including hidden units",
    ),
    (
        "L inspect",
        "Run live checks from the Review summary (read-only)",
    ),
    ("x cancel", "Stop live inspection or Review preparation"),
    ("v / D", "Review category / full-plan diagnostics"),
    (
        "U / p",
        "Clear Review selection / prepare or retry a failed list",
    ),
    (
        "o / [ ]",
        "review: original observation location / switch observations in focused details",
    ),
    (
        "f / c",
        "review: minimum measured size / clear path, size and diagnostic filters; / filters paths",
    ),
];

const NOTES: &[&str] = &[
    "Allocated: storage the filesystem reports for each path (st_blocks), like du. A hard-linked file counts for every path.",
    "Logical: apparent file length (ls -l). Sparse and compressed files differ from allocated.",
    "Unique: allocated with each file identity counted once in the whole scan, owned by its first path in path order. A directory's unique figure is smaller when a link partner lives elsewhere in the scan.",
    "None of these is 'reclaimable' space: APFS clones, snapshots and links outside the scan are invisible to a file walk.",
    "≥ marks a lower bound: something below could not be read (or the scan was interrupted). Unreadable is never shown as empty.",
    "First column: * selected, + included by a selected folder, - contains selected entries. A folder marked - stays unselected.",
    "Nested selections count once in size totals. Unique within the selection counts each shared allocation once.",
    "Labels (Label column, details, artifacts view) say what an entry appears to be and why; ~ inferred, ? ambiguous, ↳ inherited from a parent, + more labels. They never say whether anything may be deleted.",
    "Modified uses the entry’s own time. Tree modified includes the latest change observed on the entry or a scanned descendant, even when hidden. Open Details for the contributor.",
    "Partial (≥) means unseen entries may be newer. A recent observation can prove a newer-only match. Older and bounded ranges need complete evidence. Unknown means no usable time.",
    "Future times pass newer-only filters. Modification times cannot establish last access, use or whether to delete.",
    "Only an explicitly confirmed manual Sweep permanently deletes entries.",
    "Local programs may use Unix sockets to communicate. Sweep keeps sockets and their parent folders.",
    "When offered, s reviews all eligible siblings, including hidden items. Check the deletion order. Cancel restores your marks.",
    "Pause builds and file syncing before deleting. Changes can make Sweep delete a different file.",
    "If a denied entry is verified to remain, Sweep keeps its branch and can still delete other confirmed entries.",
    "A stop won't undo earlier deletions. A call in progress can still finish.",
    "Unfinished marks stay only if verified at the same path. Check 4 then D for drops. Sweep never retries deletion automatically.",
    "Cargo Review stays read-only.",
];

/// Key rows that describe live inspection: left out where the platform
/// does not offer it.
const LIVE_KEYS: &[&str] = &["L inspect"];

/// The key map of `platform`. macOS keeps [`KEYS`] whole.
pub(in crate::tui) fn keys(platform: Platform) -> Vec<(&'static str, &'static str)> {
    KEYS.iter()
        .copied()
        .filter(|(k, _)| platform.live_inspection() || !LIVE_KEYS.contains(k))
        .map(|(k, v)| match k {
            "x cancel" if !platform.live_inspection() => (k, "Stop Review preparation"),
            _ => (k, v),
        })
        .collect()
}

/// The measurement and safety notes of `platform`.
pub(in crate::tui) fn notes(platform: Platform) -> Vec<&'static str> {
    NOTES
        .iter()
        .map(|&n| match platform {
            Platform::Darwin => n,
            Platform::Linux => match n {
                "None of these is 'reclaimable' space: APFS clones, snapshots and links outside the scan are invisible to a file walk." => {
                    "None of these is 'reclaimable' space: shared extents (reflinks), snapshots and links outside the scan are invisible to a file walk."
                }
                n => n,
            },
        })
        .collect()
}

/// Wrap once when Help opens, the terminal resizes or the volume list
/// changes. Scrolling and rendering only visit the visible rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page(Arc<[Row]>);

#[derive(Debug, PartialEq, Eq)]
enum Row {
    Key {
        label: String,
        value: String,
        danger: bool,
    },
    Body(String),
    Accent(String),
    Note(String),
}

impl Row {
    fn line(&self, t: Theme) -> Line<'_> {
        match self {
            Self::Key {
                label,
                value,
                danger,
            } => {
                let warn = t.retro() && *danger;
                Line::from(vec![
                    Span::styled(label.as_str(), if warn { t.error() } else { t.accent() }),
                    Span::styled(value.as_str(), if warn { t.error() } else { t.plain() }),
                ])
            }
            Self::Body(s) => Line::styled(s.as_str(), t.plain()),
            Self::Accent(s) => Line::styled(s.as_str(), t.accent()),
            Self::Note(s) => Line::styled(s.as_str(), t.dim()),
        }
    }
}

pub(in crate::tui) fn open(app: &App, scroll: usize) -> Mode {
    let inner = usize::from(app.size.0.min(100).saturating_sub(2));
    let width = inner.saturating_sub(1);
    let mut rows = Vec::new();
    for (index, (key, value)) in keys(app.platform).into_iter().enumerate() {
        // Keep the two exit keys and the explanation on the first 40×10 page.
        if index == 2 && app.view == View::Overview {
            overview_help(app, width, &mut rows);
        }
        let column = if inner < 60 { 10 } else { 18 };
        let prefix = format!(" {key:<column$} ");
        let indent = text::width(&prefix);
        for (i, part) in details::wrap(value, inner.saturating_sub(indent))
            .into_iter()
            .enumerate()
        {
            rows.push(Row::Key {
                label: if i == 0 {
                    prefix.clone()
                } else {
                    " ".repeat(indent)
                },
                value: part,
                danger: key == "W",
            });
        }
    }
    rows.push(Row::Note(String::new()));
    for note in notes(app.platform) {
        for part in details::wrap(note, width) {
            rows.push(Row::Note(format!(" {part}")));
        }
    }
    let page = Page(rows.into());
    Mode::Help {
        scroll: scroll.min(page.bounds(app.size.1).1),
        page,
    }
}

fn overview_help(app: &App, width: usize, rows: &mut Vec<Row>) {
    let mut add = |s: &str, row: fn(String) -> Row| {
        for line in details::wrap(s, width) {
            rows.push(row(format!(" {line}")));
        }
    };
    add(report::FREE_NOW, Row::Body);
    if app.platform == Platform::Linux {
        add(report::LINUX_SPACE, Row::Body);
        add(report::QUOTA_SPACE, Row::Body);
    } else {
        add(report::MACOS_SPACE, Row::Body);
    }

    add(
        "A complete scan can cover only part of a disk. To scan elsewhere, run",
        Row::Body,
    );
    add("sweep --home  or  sweep explore PATH", Row::Accent);

    if !app.provisional()
        && let Some(volumes) = app.data.as_ref().and_then(|d| d.volumes.as_deref())
    {
        if volumes
            .iter()
            .any(|v| report::important_estimate(v).is_some())
        {
            add(report::IMPORTANT_SPACE, Row::Note);
        }
        if app.platform == Platform::Darwin && volumes.iter().any(|v| v.fs_type == "apfs") {
            add(report::APFS_SPACE, Row::Note);
        }
        if app.platform == Platform::Linux {
            if report::shares_a_device(volumes.iter().map(|v| v.device.as_str())) {
                add(report::SHARED_SPACE, Row::Note);
            }
            if volumes.iter().any(|v| v.fs_type == "btrfs") {
                add(report::BTRFS_SPACE, Row::Note);
            }
        }
        for v in volumes {
            add(
                &text::display(v.mount_point.as_os_str().as_bytes()),
                Row::Accent,
            );
            add(&overview::free_now(v), Row::Body);
            if let Some(amount) = report::important_estimate(v) {
                let label = report::IMPORTANT_LABEL;
                if text::width(label) + 1 + text::width(&amount) <= width {
                    add(&format!("{label} {amount}"), Row::Body);
                } else {
                    add(label, Row::Body);
                    add(&amount, Row::Body);
                }
            }
        }
    }

    add(
        "Default targets are known locations. --home replaces them and can miss targets outside home.",
        Row::Body,
    );
    add(
        "Skips include exclusions, filesystem boundaries and repeat visits. See e Diagnostics.",
        Row::Note,
    );
    rows.push(Row::Note(String::new()));
}

impl Page {
    pub(in crate::tui) fn bounds(&self, height: u16) -> (usize, usize) {
        // Border plus the two rows outside the dialog.
        let height = usize::from(height.saturating_sub(4));
        (height, self.0.len().saturating_sub(height))
    }

    pub(super) fn render(&self, f: &mut Frame<'_>, t: Theme, area: Rect, scroll: usize) -> Rect {
        let r = centered(area, 100, area.height);
        let block = Block::bordered().title(" Help ");
        let inner = block.inner(r);
        let lines: Vec<_> = self
            .0
            .iter()
            .skip(scroll)
            .take(inner.height.into())
            .map(|row| row.line(t))
            .collect();
        t.clear(f, r);
        f.render_widget(Paragraph::new(lines).block(block), r);

        inner
    }
}
