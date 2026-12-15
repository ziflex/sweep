//! Keyboard reference and the meaning of the measurements.

use super::{Theme, centered};
use crate::tui::app::App;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

/// The key map (also documented in docs/tui.md).
pub const KEYS: &[(&str, &str)] = &[
    ("↑/k ↓/j", "move"),
    ("PgUp PgDn ^U ^D", "page"),
    ("Home/g End/G", "first / last"),
    ("q", "quit (closes a dialog first)"),
    ("Esc", "close a dialog or leave an input"),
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
        "select / unselect (any list); - removes in the selection view",
    ),
    (
        "W",
        "Sweep selected entries · review before permanent deletion (outside Review)",
    ),
    ("V", "last Sweep report (outside Review)"),
    (
        "x / Ctrl+C",
        "cancel active Sweep · Ctrl+C while cancelling quits",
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
        "cleanup review / review the highlighted artifact (also in details); never selects it",
    ),
    (
        "v / D / V",
        "review: category / full-plan diagnostics / complete selected-unit summary",
    ),
    (
        "A / U",
        "review: atomically add all matching potential units (including offscreen) / clear review selection",
    ),
    (
        "x / p",
        "cancel Review preparation / prepare or retry a failed list · Esc returns",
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
    "Selection marks candidates only. Totals never double count: entries inside a selected directory (+) are included once, and 'unique within the selection' counts each shared allocation once.",
    "Labels (Label column, details, artifacts view) say what an entry appears to be and why; ~ inferred, ? ambiguous, ↳ inherited from a parent, + more labels. They never say whether anything may be deleted.",
    "Only an explicitly confirmed manual Sweep permanently deletes entries. Cargo Review stays read-only.",
];

pub(super) fn render(f: &mut Frame<'_>, app: &App, t: Theme, area: Rect, scroll: usize) {
    let r = centered(area, 100, area.height.saturating_sub(2));
    let mut lines: Vec<Line<'static>> = KEYS
        .iter()
        .map(|(k, v)| {
            Line::from(vec![
                Span::styled(
                    format!(" {k:<18} "),
                    if t.retro() && *k == "W" {
                        t.error()
                    } else {
                        t.accent()
                    },
                ),
                Span::styled(
                    *v,
                    if t.retro() && *k == "W" {
                        t.error()
                    } else {
                        t.plain()
                    },
                ),
            ])
        })
        .collect();
    lines.push(Line::default());
    for n in NOTES {
        lines.push(Line::from(Span::styled(format!(" {n}"), t.dim())));
    }
    let max = lines.len().saturating_sub(1);
    let title = super::rescan_status(app)
        .filter(|_| app.view == super::View::Review)
        .map_or_else(
            || " Help · Esc closes · ↑↓ scroll ".into(),
            |progress| format!(" Help · {progress} "),
        );
    t.clear(f, r);
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((u16::try_from(scroll.min(max)).unwrap_or(0), 0))
            .block(Block::bordered().title(title)),
        r,
    );
    if scroll == 0 {
        super::broom(f, t, Block::bordered().inner(r), false);
    }
}
