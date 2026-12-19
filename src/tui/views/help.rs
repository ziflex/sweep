//! Keyboard reference and the meaning of the measurements.

use super::{Theme, centered};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// The key map (also documented in docs/tui.md).
pub const KEYS: &[(&str, &str)] = &[
    ("q", "quit (close dialogs first)"),
    ("Esc", "back or close dialog"),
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
        "sort key (size, name, modified, entries, type) / reverse",
    ),
    ("/", "filter the current list by name (live)"),
    (
        "f / c",
        "filter form (min size, type, dotfiles, incomplete, ecosystem, role, unclassified) / clear filters",
    ),
    (
        "F",
        "search the whole scan (^T type, ^N name/path, >100MB minimum size)",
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
        "review remaining · skip blocked folders and all marks inside",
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
        "browse and mark with estimated sizes · press W again after refresh",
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
    "Only an explicitly confirmed manual Sweep permanently deletes entries.",
    "Cargo Review stays read-only.",
];

// Measure and render the same display rows, including the border and
// the two rows outside the dialog. Do not scroll past a full last page.
fn rows(t: Theme, width: u16) -> Vec<Line<'static>> {
    let inner = usize::from(width.min(100).saturating_sub(2));
    let mut lines = Vec::new();
    for &(key, value) in KEYS {
        let danger = t.retro() && key == "W";
        let column = if inner < 60 { 10 } else { 18 };
        let prefix = format!(" {key:<column$} ");
        let indent = super::text::width(&prefix);
        for (i, part) in super::details::wrap(value, inner.saturating_sub(indent))
            .into_iter()
            .enumerate()
        {
            let label = if i == 0 {
                prefix.clone()
            } else {
                " ".repeat(indent)
            };
            lines.push(Line::from(vec![
                Span::styled(label, if danger { t.error() } else { t.accent() }),
                Span::styled(part, if danger { t.error() } else { t.plain() }),
            ]));
        }
    }
    lines.push(Line::default());
    for note in NOTES {
        for part in super::details::wrap(note, inner.saturating_sub(1)) {
            lines.push(Line::from(Span::styled(format!(" {part}"), t.dim())));
        }
    }
    lines
}

pub(in crate::tui) fn bounds((w, h): (u16, u16)) -> (usize, usize) {
    let height = usize::from(h.saturating_sub(4));
    (height, rows(Theme::Mono, w).len().saturating_sub(height))
}

pub(super) fn render(f: &mut Frame<'_>, t: Theme, area: Rect, scroll: usize) {
    let r = centered(area, 100, area.height);
    let lines = rows(t, r.width);
    let title = " Help ";
    t.clear(f, r);
    f.render_widget(
        Paragraph::new(lines.into_iter().skip(scroll).collect::<Vec<_>>())
            .block(Block::bordered().title(title)),
        r,
    );
    if scroll == 0 {
        super::broom(f, t, Block::bordered().inner(r), false);
    }
}
