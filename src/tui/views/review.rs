//! Review renders cached rows and details. No accounting, sorting or I/O.
use super::{Hint, Theme, centered, hint, scroll};
use crate::plan::{Candidate, Estimate, UnitScope};
use crate::policy::{Applicability, Claim, CleanupUnit, Correspondence};
use crate::report::{format_bytes, plan as shared};
use crate::tui::app::App;
use crate::tui::review::{Input, Page, Preparation};
use crate::tui::text;
use ratatui::{
    Frame,
    layout::{Margin, Rect},
    text::{Line, Span},
    widgets::{Block, Paragraph},
};

pub(in crate::tui) struct Layout {
    pub heading: Rect,
    pub rows: Rect,
    pub footer: Rect,
    pub details: Option<DetailsLayout>,
}

pub(in crate::tui) struct DetailsLayout {
    pub outer: Rect,
    pub inner: Rect,
    pub modal: bool,
}

pub(in crate::tui) fn layout_for_app(app: &App) -> Layout {
    layout(
        app,
        super::body_rect(Rect::new(0, 0, app.size.0, app.size.1)),
    )
}

fn layout(app: &App, body: Rect) -> Layout {
    let mut main = body;
    let details = if !body.is_empty() && app.review.inspect && app.review.candidate().is_some() {
        let modal = !app.details_as_panel();
        let outer = if modal {
            centered(body, body.width.saturating_sub(2), body.height)
        } else {
            let width = super::PANEL_WIDTH.min(body.width / 2);
            main.width -= width;
            Rect::new(main.right(), main.y, width, main.height)
        };
        Some(DetailsLayout {
            outer,
            inner: outer.inner(Margin::new(1, 1)),
            modal,
        })
    } else {
        None
    };
    let (heading, footer) = match app.review.page {
        Page::Candidates => (1, 0),
        Page::Diagnostics => (1, 1),
        Page::Summary => (0, 0),
    };
    let heading = heading.min(main.height);
    let footer = footer.min(main.height - heading);
    Layout {
        heading: Rect::new(main.x, main.y, main.width, heading),
        rows: Rect::new(
            main.x,
            main.y + heading,
            main.width,
            main.height - heading - footer,
        ),
        footer: Rect::new(main.x, main.bottom() - footer, main.width, footer),
        details,
    }
}

pub fn estimate(e: Option<Estimate>) -> String {
    match e {
        None => "unavailable".into(),
        Some(e) => match e.observed_file_allocation_upper_bound_bytes {
            Some(n) => format!("up to {}", format_bytes(n)),
            None => format!(
                "bound unknown ({} eligible observed)",
                format_bytes(e.eligible_observed_bytes)
            ),
        },
    }
}

/// One visible candidate row before the page layout is known.
struct RowCells {
    selected: bool,
    blocked: bool,
    status: &'static str,
    measured: String,
    profile: &'static str,
    /// The allocation estimate with the full bound explanation.
    full: String,
    /// The same field without the eligible bytes of an unknown bound.
    short: String,
    path: String,
}

impl RowCells {
    fn new(c: &Candidate, selected: bool, measured: String, path: String) -> RowCells {
        let short = match c.estimate {
            Some(e) if e.observed_file_allocation_upper_bound_bytes.is_none() => {
                "bound unknown".into()
            }
            e => estimate(e),
        };
        RowCells {
            selected,
            blocked: c.status() == crate::plan::Status::Blocked,
            status: c.status().as_str(),
            measured,
            profile: c.profile().map_or("outside profile", |p| p.as_str()),
            full: format!("file allocation estimate {}", estimate(c.estimate)),
            short: format!("file allocation estimate {short}"),
            path,
        }
    }
}

#[derive(Default)]
struct Widest {
    status: usize,
    measured: usize,
    profile: usize,
    full: usize,
    short: usize,
    path: usize,
}

/// Column widths shared by every visible row: a field appears on every row
/// or none, so the estimates and paths line up.
struct RowLayout {
    status: usize,
    measured: usize,
    profile: Option<usize>,
    /// Whether the full estimate is shown, and the column width.
    allocation: Option<(bool, usize)>,
}

fn row_layout<'a>(rows: impl IntoIterator<Item = &'a RowCells>, width: usize) -> RowLayout {
    let w = rows.into_iter().fold(Widest::default(), |w, r| Widest {
        status: w.status.max(text::width(r.status)),
        measured: w.measured.max(text::width(&r.measured)),
        profile: w.profile.max(text::width(r.profile)),
        full: w.full.max(text::width(&r.full)),
        short: w.short.max(text::width(&r.short)),
        path: w.path.max(text::width(&r.path)),
    });
    // "{mark} {status} {measured} "
    let prefix = |status: usize, measured: usize| status + measured + 4;
    let (status, measured) = (w.status.max(11), w.measured.max(12));
    // Drop padding on every row before losing a project name. The final
    // component alone is usually just "target".
    let (status, measured) = if prefix(status, measured) + w.path <= width {
        (status, measured)
    } else {
        (w.status, w.measured)
    };
    let spare = width.saturating_sub(prefix(status, measured) + w.path);
    // Add only whole fields, each followed by a space. The full bound
    // explanation remains in details.
    let allocation = if w.full < spare {
        Some((true, w.full + 1))
    } else if w.short < spare {
        Some((false, w.short + 1))
    } else {
        None
    };
    let used = allocation.map_or(0, |(_, cells)| cells);
    let profile = w.profile.max(20) + 1;
    RowLayout {
        status,
        measured,
        profile: (profile + used <= spare).then_some(profile),
        allocation,
    }
}

// Mark, status and the rest stay separate for styling. Joined, they are
// the row text in every theme.
fn candidate_row(r: &RowCells, l: &RowLayout, width: usize) -> (&'static str, String, String) {
    let mark = if r.selected { "*" } else { " " };
    let status = format!(" {} ", text::pad(r.status, l.status));
    let mut rest = format!("{} ", text::rpad(&r.measured, l.measured));
    if let Some(cells) = l.profile {
        rest.push_str(&text::pad(r.profile, cells));
    }
    if let Some((full, cells)) = l.allocation {
        rest.push_str(&text::pad(if full { &r.full } else { &r.short }, cells));
    }
    let room = width.saturating_sub(text::width(mark) + text::width(&status) + text::width(&rest));
    rest.push_str(&text::fit_left(&r.path, room));
    (mark, status, rest)
}

fn applicability(a: Applicability) -> String {
    match a {
        Applicability::Unknown => "release applicability unknown".into(),
        Applicability::Independent { basis } => format!("release independent: {basis}"),
        Applicability::Exact { tool, releases } => format!(
            "{tool}: exact releases {}",
            releases
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Applicability::Pinned {
            tool,
            revision,
            correspondence,
        } => match correspondence {
            Correspondence::Unestablished => {
                format!("{tool} revision {revision}; release correspondence unestablished")
            }
            Correspondence::Established { releases, basis } => format!(
                "{tool} revision {revision}; releases {} ({basis})",
                releases
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        },
        Applicability::Range {
            tool,
            from,
            until,
            basis,
        } => format!("{tool}: releases {from} to {until} ({basis})"),
    }
}
fn wrap(lines: Vec<String>, width: usize) -> Vec<String> {
    lines
        .into_iter()
        .flat_map(|s| super::details::wrap(&s, width.max(1)))
        .collect()
}

/// Prepared on a focus/observation/width change, never by render.
pub fn build_details(app: &App, width: usize) -> Vec<String> {
    let (Some(handle), Some(c)) = (app.review.plan.as_ref(), app.review.candidate()) else {
        return Vec::new();
    };
    let p = &handle.0;
    let a = c.assessment();
    let path = |b: &[u8]| text::display_path(b, &app.home);
    let mut lines = vec![
        format!("Path: {}", path(c.path.as_os_str().as_encoded_bytes())),
        format!(
            "Status: {} · profile {}",
            c.status().as_str(),
            c.profile().map_or("outside profile", |p| p.as_str())
        ),
        format!("Disposition: {}", a.disposition.as_str()),
        format!(
            "Capability: {} (not implementation or authorization)",
            a.capability.as_str()
        ),
    ];
    match a.scope {
        UnitScope::CompetingObservations=>lines.push("Scope: unresolved; observation authority unestablished. No consolidated measurement or release estimate.".into()),
        UnitScope::Observed(unit)=>{lines.push(format!("Unit scope: {}",unit.as_str()));if let CleanupUnit::Unresolved(b)=unit{lines.push(shared::boundary(p,b).display(path));}},
    }
    lines.push(format!(
        "Effects: {}",
        a.effects
            .iter()
            .map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    lines.push(format!(
        "Impacts: {}",
        a.impacts
            .iter()
            .map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for finding in c.findings() {
        lines.push(shared::finding(p.scan(), *finding).display(path));
    }
    for q in &c.qualifications {
        lines.push(format!(
            "Requirement: {} — {}",
            q.requirement.as_str(),
            q.state.as_str()
        ));
    }
    lines.push(format!(
        "Estimated file allocation for this unit alone: {}",
        estimate(c.estimate)
    ));
    let count = c.observations().count();
    if let Some(view) = c
        .observations()
        .nth(app.review.observation.min(count.saturating_sub(1)))
    {
        lines.push(format!(
            "Observation {}/{} ([ / ] switches)",
            app.review.observation + 1,
            count
        ));
        let raw = crate::storage::locate::path_of(p.scan(), view.assessment.node);
        lines.push(format!("Observed path: {}", path(&raw)));
        lines.push(format!(
            "Observation assessment: {} / {}",
            view.assessment.disposition.as_str(),
            view.assessment.capability.as_str()
        ));
        let measured = view.measured;
        lines.push(format!(
            "Observation measured: logical {} · allocated {} · unique (scan) {}{}",
            format_bytes(measured.logical),
            format_bytes(measured.allocated),
            format_bytes(measured.unique),
            if view.complete { "" } else { " (lower bounds)" }
        ));
        for e in &view.evidence {
            lines.push(format!(
                "Classification: {} · {} · {} · {}",
                e.rule().label,
                e.confidence.as_str(),
                e.basis().as_str(),
                if e.is_direct() { "direct" } else { "inherited" }
            ));
            lines.push(format!(
                "Rule {} · source {} · provenance {}",
                e.rule().id,
                e.rule().source,
                e.provenance.as_str()
            ));
        }
        for applied in &view.assessment.applied {
            let policy = p.policy(applied.policy);
            lines.push(format!(
                "Policy {} · rule {}: {}",
                policy.id,
                applied.rule.rule().id,
                policy.explanation
            ));
            for e in policy.evidence.iter().filter(|e| {
                e.applies_to(applied.rule.rule())
                    && e.supports.iter().any(|c| c != Claim::Lifecycle)
            }) {
                lines.push(format!(
                    "Policy evidence {}: {} · claims {} · {}",
                    e.source,
                    e.status.as_str(),
                    e.supports
                        .iter()
                        .filter(|c| *c != Claim::Lifecycle)
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    applicability(e.applies)
                ));
            }
        }
        for reason in &view.assessment.reasons {
            lines.push(shared::reason(p, *reason).display(path));
        }
        for finding in &view.findings {
            lines.push(shared::finding(p.scan(), *finding).display(path));
        }
    }
    if let Some(e) = c.estimate {
        lines.extend(sharing(e));
    }
    lines.push(shared::LIMITATION.into());
    lines.push("Live requirements remain outstanding. Review changes nothing on disk.".into());
    wrap(lines, width)
}
fn sharing(e: Estimate) -> Vec<String> {
    vec![
        format!(
            "Surviving hard-link allocations: {}",
            e.observed_surviving_allocations
        ),
        format!(
            "Inferred unobserved links: {} allocations",
            e.inferred_unobserved_allocations
        ),
        format!(
            "Indeterminate: {} allocations, {} entries",
            e.indeterminate_allocations, e.indeterminate_entries
        ),
    ]
}
pub fn build_summary(app: &App, width: usize) -> Vec<String> {
    let (Some(handle), Some(a)) = (app.review.plan.as_ref(), app.review.accounting.as_ref()) else {
        return Vec::new();
    };
    let t = a.totals;
    let mut lines = vec![
        "READ-ONLY REVIEW SUMMARY — no filesystem mutation occurred".into(),
        format!(
            "{} exact cleanup units selected (including hidden units)",
            t.units
        ),
        format!(
            "Logical {} · allocated {} · unique (scan) {}",
            format_bytes(t.measured.logical),
            format_bytes(t.measured.allocated),
            format_bytes(t.measured.unique)
        ),
        format!(
            "Estimated observed file allocation: {}",
            estimate(Some(t.estimate))
        ),
    ];
    if let Some(r) = &app.review.live_report {
        let mut live = vec![
            format!(
                "{} live observations · {} · {:.3}s",
                if app.review.historical {
                    "Historical"
                } else if r
                    .units
                    .iter()
                    .any(|u| u.outcome == crate::qualify::Outcome::Cancelled)
                {
                    "Cancelled"
                } else if r
                    .units
                    .iter()
                    .any(|u| u.outcome == crate::qualify::Outcome::Superseded)
                {
                    "Superseded"
                } else if r
                    .units
                    .iter()
                    .any(|u| u.outcome == crate::qualify::Outcome::Failed)
                {
                    "Failed"
                } else {
                    "Completed"
                },
                r.start
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|d| i64::try_from(d.as_nanos()).ok())
                    .map(crate::report::units::rfc3339_utc)
                    .unwrap_or_else(|| String::from("time unavailable")),
                r.elapsed.as_secs_f64()
            ),
            format!(
                "Processes: {} listed, {} identified, {} denied calls, {} lost, {} incomplete · unavailable {}",
                r.coverage.listed,
                r.coverage.identified,
                r.coverage.denied,
                r.coverage.lost,
                r.coverage.incomplete,
                r.coverage.unavailable
            ),
        ];
        for u in &r.units {
            live.push(format!(
                "{} · {:?} · {} entries examined",
                text::display(u.path.as_os_str().as_encoded_bytes()),
                u.outcome,
                u.entries
            ));
            use crate::qualify::RegistryStatus;
            match u.registry {
                RegistryStatus::Equivalent => {
                    live.push("  Registered locations and sources matched".into())
                }
                RegistryStatus::Changed => {
                    live.push("  Registered location or source changed".into())
                }
                RegistryStatus::Unobserved | RegistryStatus::Incomplete => (),
            }
            use crate::qualify::RootContextStatus;
            let roots = &u.root_context;
            if roots.status != RootContextStatus::Unobserved {
                let status = match roots.status {
                    RootContextStatus::Equivalent => "matched",
                    RootContextStatus::Changed => "changed",
                    _ => "incomplete",
                };
                live.push(format!(
                    "  Root context {status} · {} relevant · {} separate · {} absent · {} attachments",
                    roots.relevant, roots.separate, roots.absent, roots.attachments
                ));
            }
            if !u.examined {
                live.push("  No filesystem observations reported".into())
            }
            if u.needs_new_plan {
                live.push("Snapshot estimate · new scan and plan required".into())
            }
            for c in &u.checks {
                let source = match c.source {
                    crate::qualify::Source::Namespace => "namespace",
                    crate::qualify::Source::PolicyContext => "policy replay",
                    crate::qualify::Source::MountStatus => "mounts",
                    crate::qualify::Source::ProcessInventory => "process inventory",
                };
                let mut summary = format!(
                    "  {} · {} · {source} · {}",
                    c.requirement.as_str(),
                    c.state.as_str(),
                    c.reason,
                );
                let mut shown = vec![&c.reason];
                for finding in &u.findings {
                    if finding.contradicts(c.requirement) && !shown.contains(&&finding.reason) {
                        summary.push_str(&format!(", {}", finding.reason));
                        shown.push(&finding.reason);
                    }
                }
                live.push(summary);
            }
            for finding in &u.findings {
                let mut line = format!(
                    "  {} · {} · {}",
                    finding.origin.label(),
                    finding.reason,
                    text::display(finding.path.as_os_str().as_encoded_bytes())
                );
                if finding.count > 1 {
                    line.push_str(&format!(" · {} more omitted", finding.count - 1));
                }
                live.push(line);
            }
            if u.omitted_uses > 0 {
                live.push(format!(
                    "  {} additional relevant observations",
                    u.omitted_uses
                ));
            }
            for resource in &u.uses {
                live.push(format!(
                    "  PID {} started {}.{:06} · {}",
                    resource.pid,
                    resource.start.0,
                    resource.start.1,
                    resource.usage.description()
                ))
            }
        }
        live.push(
            "Conditions can change after inspection. Execution would require fresh checks.".into(),
        );
        live.push("Snapshot assessment".into());
        lines.splice(1..1, live);
    }
    if let Some(message) = &app.review.live_status {
        lines.insert(1, message.clone());
    }
    lines.extend(sharing(t.estimate));
    lines.push(shared::LIMITATION.into());
    lines.push(format!(
        "Effects: {}",
        a.effects
            .iter()
            .map(|e| e.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    lines.push(format!(
        "Impacts: {}",
        a.impacts
            .iter()
            .map(|e| e.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for q in &a.qualifications {
        lines.push(format!(
            "Outstanding qualification: {} — {}",
            q.requirement.as_str(),
            q.state.as_str()
        ));
    }
    lines.push("Selected units:".into());
    for id in &a.units {
        if let Ok(c) = handle.0.candidate(id) {
            lines.push(text::display(c.path.as_os_str().as_encoded_bytes()));
            lines.push(format!(
                "  Impacts: {}",
                c.assessment()
                    .impacts
                    .iter()
                    .map(|e| e.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    wrap(lines, width)
}
pub(super) fn hints(app: &App) -> Vec<Hint> {
    let r = &app.review;
    if let Some(input) = &r.input {
        return match input {
            Input::Path => vec![hint("Enter keep"), hint("Esc clear")],
            Input::Minimum(_) => vec![hint("Enter apply"), hint("Esc cancel")],
        };
    }
    if r.clear_confirm {
        return super::confirm_hints();
    }
    let mut keys = Vec::new();
    let back = hint("Esc back").essential();
    if let Some(detail) = layout_for_app(app).details
        && (detail.modal || r.focused)
    {
        keys.push(scroll());
        keys.push(hint("PgUp/PgDn page").secondary());
        if let Some(c) = r.candidate() {
            if c.observations().nth(1).is_some() {
                keys.push(hint("[/] observation").compact("[/] prev/next"));
            }
            if c.observations().next().is_some() {
                keys.push(hint("o location"));
            }
        }
        keys.push(back);
        return keys;
    }
    if r.preparation != Preparation::Available {
        if matches!(r.preparation, Preparation::Preparing(_)) {
            keys.push(hint("x cancel preparation").compact("x cancel").essential());
        } else if !app.phase.scanning() && !app.queries_lost {
            keys.push(
                if matches!(
                    r.preparation,
                    Preparation::Cancelled | Preparation::Failed(_)
                ) {
                    hint("p retry preparation").compact("p retry")
                } else {
                    hint("p prepare")
                }
                .essential(),
            );
        }
    } else {
        match r.page {
            Page::Summary => {
                keys.push(scroll());
                if r.selected() > 0 && !app.phase.scanning() && app.platform.live_inspection() {
                    keys.push(hint("L inspect live selection").compact("L inspect"));
                }
            }
            Page::Diagnostics if !r.is_empty() => {
                keys.extend([
                    hint("↑↓ move"),
                    hint("Enter observations").compact("Enter open"),
                ]);
            }
            Page::Candidates => {
                if let Some(c) = r.candidate() {
                    keys.extend([hint("↑↓ move"), hint("Enter inspect").compact("Enter view")]);
                    if c.status() == crate::plan::Status::Potential {
                        let selected = r.selection.as_ref().is_some_and(|s| s.contains(c.id()));
                        keys.push(if selected {
                            hint("Space unmark")
                        } else {
                            hint("Space select").compact("Space mark")
                        });
                        if r.rows_pending().is_none() && !selected {
                            keys.push(hint("A add matching").secondary());
                        }
                    }
                } else if r.presented_rows().is_none()
                    && r.rows_pending().is_none()
                    && !app.queries_lost
                {
                    keys.push(hint("p retry list").compact("p retry").essential());
                }
                keys.extend([
                    hint("v category").secondary(),
                    hint("/ path").secondary(),
                    hint("f minimum").secondary(),
                ]);
                if r.spec.min_size > 0 || !r.spec.text.is_empty() || r.spec.diagnostic.is_some() {
                    keys.push(hint("c clear filters").compact("c clear"));
                }
                keys.push(hint("D diagnostics").secondary());
            }
            _ => {}
        }
        if r.active_live.is_some() && !r.cancelling_live {
            keys.push(hint("x cancel inspection").compact("x cancel").essential());
        }
        if r.page != Page::Summary {
            keys.push(hint("V summary").secondary());
        }
        if r.selected() > 0 {
            keys.push(hint("U clear").secondary());
        }
    }
    keys.push(hint("? help"));
    super::progress::rescan_keys(app, &mut keys);
    keys.push(back);
    keys
}
pub fn status(app: &App) -> String {
    status_for_width(app, app.size.0 as usize)
}

pub(super) fn status_for_width(app: &App, width: usize) -> String {
    let r = &app.review;
    if let Some(Input::Minimum(s)) = &r.input {
        return super::editor(
            &format!("Minimum {} bytes: ", r.spec.measure.label()),
            s,
            width,
        );
    }
    if matches!(r.input, Some(Input::Path)) {
        return super::editor("Path filter: ", &r.spec.text, width);
    }
    let shows_candidate_list = r.page == Page::Candidates && (!r.inspect || app.details_as_panel());
    let visibility = if shows_candidate_list && r.rows_pending().is_some() {
        "visibility updating".into()
    } else if let Some(hidden) = r.hidden_selected().filter(|_| shows_candidate_list) {
        format!("{hidden} hidden")
    } else {
        "visibility unavailable".into()
    };
    let estimate = if r.accounting_pending.is_some() {
        "Calculating".into()
    } else if let Some(e) = &r.accounting_error {
        format!("Failed: {}", text::display(e.as_bytes()))
    } else {
        r.accounting.as_ref().map_or("not calculated".into(), |a| {
            estimate(Some(a.totals.estimate))
        })
    };
    let selected = r.selected();
    let full =
        format!("{selected} selected · {visibility} · estimated file allocation: {estimate}");
    if text::width(&full) <= width {
        return full;
    }
    let concise = format!("{selected} selected · {visibility} · {estimate}");
    if text::width(&concise) <= width {
        return concise;
    }
    let hidden = match visibility.as_str() {
        "visibility unavailable" => "hidden n/a",
        "visibility updating" => "updating",
        other => other,
    };
    if width < 34 && !shows_candidate_list {
        format!("{selected} sel · {estimate}")
    } else {
        format!("{selected} sel · {hidden} · {estimate}")
    }
}
pub fn render(f: &mut Frame<'_>, app: &App, t: Theme, context: Rect, body: Rect) {
    let r = &app.review;
    let notice = r
        .input
        .as_ref()
        .and_then(|_| super::rescan_status(app).or_else(|| app.message.clone()));
    let heading = if let Some(notice) = notice {
        format!(" {notice}")
    } else {
        format!(
            " READ-ONLY REVIEW · {} · {} · {}",
            r.spec.category.label(),
            r.spec.measure.label(),
            r.spec.sort.label()
        )
    };
    f.render_widget(
        Paragraph::new(text::fit(&heading, context.width as usize).into_owned())
            .style(if t.retro() { t.bold() } else { t.plain() }),
        context,
    );
    let message = match &r.preparation {
        Preparation::NotPrepared => Some("No plan prepared for this scan".to_string()),
        Preparation::Stale => Some("New scan: review cleared.".to_string()),
        Preparation::Preparing(_) => Some("Preparing review in background".into()),
        Preparation::Cancelled => Some("Preparation cancelled; no partial plan published".into()),
        Preparation::Failed(e) => Some(format!(
            "Preparation failed: {}",
            text::display(e.as_bytes())
        )),
        Preparation::Available => None,
    };
    if let Some(message) = message {
        f.render_widget(
            Paragraph::new(message)
                .style(
                    if t.retro() && matches!(r.preparation, Preparation::Failed(_)) {
                        t.error()
                    } else {
                        t.plain()
                    },
                )
                .wrap(ratatui::widgets::Wrap { trim: false }),
            body,
        );
        return;
    }
    let layout = layout(app, body);
    if r.page == Page::Summary {
        let lines = if r.accounting_pending.is_some() {
            vec!["Calculating current selection…".into()]
        } else if let Some(e) = &r.accounting_error {
            vec![format!(
                "Accounting failed: {}",
                text::display(e.as_bytes())
            )]
        } else {
            r.summary_cache
                .iter()
                .skip(r.summary_scroll)
                .take(layout.rows.height as usize)
                .cloned()
                .collect()
        };
        f.render_widget(
            Paragraph::new(lines.into_iter().map(Line::from).collect::<Vec<_>>()).style(
                if t.retro() && r.accounting_error.is_some() {
                    t.error()
                } else {
                    t.plain()
                },
            ),
            layout.rows,
        );
        render_clear_confirmation(f, app, t, body);
        return;
    }
    let width = layout.rows.width as usize;
    let count = r.plan.as_ref().map(|p| p.0.counts()).unwrap_or_default();
    let counts = format!(
        " Potential {} · blocked {} · excluded {} · unsupported {}",
        count.potential, count.blocked, count.excluded, count.unsupported
    );
    f.render_widget(
        Paragraph::new(text::fit(&counts, width).into_owned()).style(if t.retro() {
            t.dim()
        } else {
            t.plain()
        }),
        layout.heading,
    );
    if r.page == Page::Diagnostics {
        if let Some(p) = &r.plan {
            let lines =
                p.0.diagnostic_summaries()
                    .iter()
                    .enumerate()
                    .skip(r.cursor.offset)
                    .take(layout.rows.height as usize)
                    .map(|(i, d)| {
                        let row = t.row(i == r.cursor.index);
                        row.finish(
                            Line::from(Span::styled(
                                text::fit(
                                    &format!(
                                        "{} [{}] {} — {} candidates / {} observations",
                                        d.profile.map_or("other", |p| p.as_str()),
                                        d.status.as_str(),
                                        d.reason.label(),
                                        d.candidate_count,
                                        d.observation_count
                                    ),
                                    width,
                                )
                                .into_owned(),
                                if t.retro() && d.status == crate::plan::Status::Blocked {
                                    row.warning
                                } else {
                                    t.plain()
                                },
                            )),
                            width,
                        )
                    })
                    .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(lines), layout.rows);
            f.render_widget(
                Paragraph::new(
                    text::fit(" Reasons overlap; counts include filtered rows.", width)
                        .into_owned(),
                ),
                layout.footer,
            );
        }
    } else {
        let mut lines = Vec::new();
        if let Some(error) = r.rows_failure() {
            lines.push(Line::styled(
                format!("List failed: {}", text::display(error.as_bytes())),
                if t.retro() { t.error() } else { t.plain() },
            ));
        } else if let (Some(rows), Some(p)) = (r.presented_rows(), &r.plan) {
            let visible: Vec<(usize, RowCells)> = rows
                .rows
                .iter()
                .enumerate()
                .skip(r.cursor.offset)
                .take(layout.rows.height as usize)
                .filter_map(|(i, id)| {
                    let c = p.0.candidate(id).ok()?;
                    let selected = r.selection.as_ref().is_some_and(|s| s.contains(id));
                    let measured = c.single_observation().map_or("? competing".into(), |o| {
                        text::size(r.spec.measure.of(&o.measured), !o.complete)
                    });
                    let path = text::display_path(c.path.as_os_str().as_encoded_bytes(), &app.home);
                    Some((i, RowCells::new(c, selected, measured, path)))
                })
                .collect();
            let columns = row_layout(visible.iter().map(|(_, cells)| cells), width);
            for (i, cells) in &visible {
                let focused = *i == r.cursor.index;
                let styles = t.row(focused);
                let (marker, status, rest) = candidate_row(cells, &columns, width);
                let line = if t.retro() {
                    Line::from(vec![
                        Span::styled(marker, styles.mark),
                        Span::styled(
                            status,
                            if cells.blocked {
                                styles.warning
                            } else {
                                styles.secondary
                            },
                        ),
                        Span::raw(rest),
                    ])
                } else {
                    Line::from(Span::styled(
                        format!("{marker}{status}{rest}"),
                        if cells.selected && !focused {
                            t.mark()
                        } else {
                            t.plain()
                        },
                    ))
                };
                lines.push(styles.finish(line, width));
            }
            if rows.rows.is_empty() {
                lines.push(Line::from("No matching candidates"));
            }
        } else if r.rows_pending().is_some() {
            lines.push(Line::from("Preparing candidate list…"));
        } else {
            lines.push(Line::from("Candidate list unavailable"));
        }
        let mut paragraph = Paragraph::new(lines);
        if r.rows_failure().is_some() {
            paragraph = paragraph.wrap(ratatui::widgets::Wrap { trim: false });
        }
        f.render_widget(paragraph, layout.rows);
    }
    if let Some(detail) = layout.details {
        let area = detail.outer;
        let height = detail.inner.height as usize;
        let lines = r
            .detail_cache
            .iter()
            .skip(r.scroll)
            .take(height)
            .cloned()
            .map(Line::from)
            .collect::<Vec<_>>();
        t.clear(f, area);
        f.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .border_style(if t.retro() && (detail.modal || r.focused) {
                        t.accent()
                    } else {
                        t.plain()
                    })
                    .title(" Review details "),
            ),
            area,
        );
    }
    render_clear_confirmation(f, app, t, body);
}

fn render_clear_confirmation(f: &mut Frame<'_>, app: &App, t: Theme, body: Rect) {
    if app.review.clear_confirm {
        let area = centered(body, 60, 5);
        t.clear(f, area);
        f.render_widget(
            Paragraph::new("Clear the entire review selection?\nNothing on disk changes.")
                .wrap(ratatui::widgets::Wrap { trim: false })
                .block(Block::bordered().title(" Review selection ")),
            area,
        );
    }
}
