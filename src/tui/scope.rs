//! The scope chooser works entirely from the installed scan. Keep the
//! native paths separate from the wrapped, terminal-safe preview rows.

use super::app::{App, Effect, Loaded, Mode, Msg, Phase, scroll_key};
use super::driver::{Locations, Scope};
use super::{text, views};
use crate::platform::Kind;
use crate::storage::{RootStatus, ScanResult, State};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// The first frame after a pending scope ends changes the meaning of
/// input. Keep its timestamp even after later redraws and query updates.
#[derive(Debug)]
pub(super) enum ScopeFrame {
    Unchanged,
    Waiting,
    TooSmall(Instant),
    Visible(Instant),
}

impl ScopeFrame {
    pub(super) fn drawn(&mut self, at: Instant, usable: bool) {
        match self {
            Self::Waiting | Self::TooSmall(_) if usable => *self = Self::Visible(at),
            Self::Waiting => *self = Self::TooSmall(at),
            _ => {}
        }
    }

    pub(super) fn accepts(&self, at: Instant, msg: &Msg) -> bool {
        if !matches!(msg, Msg::Key(_) | Msg::Paste(_)) {
            return true;
        }

        match self {
            Self::Unchanged => true,
            Self::Waiting => false,
            Self::Visible(since) => at >= *since,
            // Keep the exit keys on the resize notice usable. The scan
            // itself still needs a frame before it can receive commands.
            Self::TooSmall(since) => {
                let Msg::Key(key) = msg else { return false };
                let interrupt = key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('c' | 'C'));

                at >= *since && (interrupt || matches!(key.code, KeyCode::Esc | KeyCode::Char('q')))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Defaults,
    Home,
    Directory,
    Previous,
    Applications,
}

impl Choice {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Defaults => "Default targets",
            Self::Home => "Home",
            Self::Directory => "Directory…",
            Self::Previous => "Previous paths",
            Self::Applications => "Applications…",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Proposal {
    Defaults(Arc<[PathBuf]>),
    Home(PathBuf),
    Directory(PathBuf),
    Previous(Arc<[PathBuf]>),
    Applications(Locations),
}

impl Proposal {
    fn roots(&self) -> &[PathBuf] {
        match self {
            Self::Defaults(paths) | Self::Previous(paths) => paths,
            Self::Home(path) | Self::Directory(path) => std::slice::from_ref(path),
            Self::Applications(locations) => &locations.paths,
        }
    }

    pub(super) fn confirmed_defaults(&self) -> Option<Arc<[PathBuf]>> {
        match self {
            Self::Defaults(paths) => Some(paths.clone()),
            Self::Applications(locations) => Some(locations.paths.clone()),
            _ => None,
        }
    }

    pub(super) fn locations(&self) -> Option<&Locations> {
        match self {
            Self::Applications(locations) => Some(locations),
            _ => None,
        }
    }

    fn scope(&self) -> Scope {
        match self {
            Self::Defaults(_) => Scope::Defaults,
            Self::Home(path) => Scope::Home(path.clone()),
            Self::Directory(_) | Self::Previous(_) => Scope::Paths(self.roots().to_vec()),
            Self::Applications(locations) => Scope::Applications(locations.clone()),
        }
    }

    pub(super) fn title(&self) -> String {
        match self {
            Self::Applications(_) => "Applications".into(),
            Self::Home(_) => Choice::Home.label().into(),
            Self::Defaults(_) => Choice::Defaults.label().into(),
            _ if self.roots().len() == 1 => "Selected path".into(),
            _ => format!("Selected paths ({})", self.roots().len()),
        }
    }

    // A failed root can have a tree and metadata but no listing. An empty
    // committed directory is usable, as is a listing with a readable prefix.
    pub(super) fn check(&self, result: &ScanResult) -> Result<(), &'static str> {
        if let Self::Applications(locations) = self {
            return locations.check(result);
        }

        let roots = result.roots();

        if self.roots().is_empty()
            || !self
                .roots()
                .iter()
                .map(|p| p.as_os_str())
                .eq(roots.iter().map(|r| r.requested.as_os_str()))
        {
            return Err("Unexpected scan locations");
        }

        if matches!(self, Self::Directory(_)) {
            let root = &roots[0];

            let Some(id) = root.node else {
                return Err(if root.status == RootStatus::Missing {
                    "Directory missing"
                } else {
                    "Directory inaccessible"
                });
            };

            match result.node(id).kind() {
                Kind::Dir => {}
                Kind::Symlink => return Err("Symlink not followed"),
                _ => return Err("Not a directory"),
            }
        }

        if !result.trees().iter().any(|&id| {
            let n = result.node(id);
            n.state() == State::Scanned || (n.state() == State::Unreadable && n.child_count() > 0)
        }) {
            return Err("No readable locations");
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Page {
    Menu,
    Directory,
    Location {
        locations: Locations,
        files: bool,
    },
    Preview {
        proposal: Proposal,
        rows: Arc<[String]>,
        top: usize,
        scan: bool,
        revised: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chooser {
    pub(super) choice: Choice,
    pub(super) input: String,
    pub(super) note: Option<String>,
    pub(super) page: Page,
}

impl Chooser {
    fn new() -> Self {
        Self {
            choice: Choice::Defaults,
            input: String::new(),
            note: None,
            page: Page::Menu,
        }
    }

    fn propose(&self, app: &App, data: &Loaded) -> Result<Proposal, String> {
        let proposal = match self.choice {
            Choice::Defaults => {
                app.scope_home.require().map_err(|e| e.to_string())?;
                // Context anchors (e.g. personal folders) belong only to
                // classification. They must never become traversal roots.
                let ids = crate::targets::registry_ids(app.platform);
                let roots = data
                    .locations
                    .locations()
                    .targets
                    .iter()
                    .filter(|(id, _, _)| ids.contains(id))
                    .map(|(_, bytes, _)| PathBuf::from(OsStr::from_bytes(bytes)))
                    .collect();
                Proposal::Defaults(roots)
            }
            Choice::Home => Proposal::Home(
                app.scope_home
                    .require()
                    .map_err(|e| e.to_string())?
                    .to_owned(),
            ),
            Choice::Directory => {
                let path = app
                    .scope_home
                    .expand(Path::new(&self.input))
                    .map_err(|e| e.to_string())?;

                if !path.is_absolute() {
                    return Err("Use an absolute path, ~ or ~/…".into());
                }

                Proposal::Directory(path)
            }
            Choice::Previous => Proposal::Previous(app.previous_paths.clone().into()),
            Choice::Applications => return Err("Choose application locations".into()),
        };

        if proposal.scope() == data.request.scope {
            return Err("Already active · close and r to rescan".into());
        }

        Ok(proposal)
    }

    fn preview(&mut self, app: &App, proposal: Proposal, revised: bool) {
        let scan = !revised
            && app.selection.set.is_empty()
            && app.review.selected() == 0
            && proposal.locations().is_none_or(Locations::can_scan);
        self.note = None;
        self.page = Page::Preview {
            proposal,
            rows: Arc::default(),
            top: 0,
            scan,
            revised,
        };
        self.resize(app.size);
    }

    pub(super) fn resize(&mut self, size: (u16, u16)) {
        let Page::Preview {
            proposal,
            rows,
            top,
            ..
        } = &mut self.page
        else {
            return;
        };
        // Keep the previously visible path in view as its wrapping changes.
        let anchor = rows.iter().take(*top).map(String::len).sum::<usize>();
        let width = usize::from(size.0.clamp(views::MIN_WIDTH, 100) - 2);
        let notes = proposal
            .locations()
            .and_then(|l| l.cache.as_ref())
            .into_iter()
            .flat_map(|cache| cache.notes())
            .flat_map(|note| views::details::wrap(note, width));

        *rows = proposal
            .roots()
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                let path = text::display(p.as_os_str().as_bytes());
                let role = proposal
                    .locations()
                    .map_or_else(String::new, |l| format!("{} · ", l.role(i)));
                views::details::wrap(&format!("{}. {role}{path}", i + 1), width)
            })
            .chain(notes)
            .collect();
        let mut bytes = 0;
        *top = rows
            .iter()
            .take_while(|row| {
                bytes += row.len();
                bytes <= anchor
            })
            .count()
            .min(rows.len().saturating_sub(Self::height(size)));
    }

    pub(super) fn height(size: (u16, u16)) -> usize {
        usize::from(size.1.saturating_sub(7)).max(1)
    }

    fn edit(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);

        match key.code {
            KeyCode::Backspace => {
                self.input.pop();
                self.note = None;
            }
            KeyCode::Char('u') if control => {
                self.input.clear();
                self.note = None;
            }
            KeyCode::Char(c) if !control => self.paste(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    pub(super) fn paste(&mut self, s: &str) {
        if !matches!(self.page, Page::Directory | Page::Location { .. }) {
            return;
        }

        if s.chars().any(char::is_control) {
            self.note = Some("Paste a single path without controls".into());
        } else if self.input.len() + s.len() > 4096 {
            self.note = Some("Path too long".into());
        } else {
            self.input.push_str(s);
            self.note = None;
        }
    }
}

impl App {
    pub(super) fn scope_choices(&self) -> &'static [Choice] {
        const ALL: &[Choice] = &[
            Choice::Defaults,
            Choice::Home,
            Choice::Directory,
            Choice::Previous,
            Choice::Applications,
        ];

        if self.previous_paths.is_empty() {
            &[
                Choice::Defaults,
                Choice::Home,
                Choice::Directory,
                Choice::Applications,
            ]
        } else {
            ALL
        }
    }

    pub(super) fn open_scope(&mut self) {
        if self.provisional() {
            self.message = Some("Finish the required refresh first".into());
        } else if self.scanner_lost {
            self.message = Some("Scanner stopped. Restart Sweep".into());
        } else if self.phase == Phase::Browsing
            && self.data.is_some()
            && self.view != super::View::Review
        {
            self.mode = Mode::Scope(Box::new(Chooser::new()));
        }
    }

    pub(super) fn revised_scope(&mut self, roots: Arc<[PathBuf]>) {
        let mut chooser = Chooser::new();
        chooser.preview(self, Proposal::Defaults(roots), true);
        self.mode = Mode::Scope(Box::new(chooser));
    }

    pub(super) fn application_preview(&mut self, locations: Locations, revised: bool) {
        if !revised {
            let Mode::Scope(c) = &self.mode else { return };

            match &c.page {
                Page::Menu if c.choice == Choice::Applications && locations.cache.is_none() => {}
                Page::Preview {
                    proposal: Proposal::Applications(old),
                    ..
                } if locations.cache.is_some() => {
                    let mut original = locations.clone();
                    original.exclude_caches();

                    if &original != old {
                        return;
                    }
                }
                _ => return,
            }
        }

        let mut chooser = Chooser::new();
        chooser.choice = Choice::Applications;
        let caches = locations.cache.is_some();
        chooser.preview(self, Proposal::Applications(locations), revised);

        if caches && let Page::Preview { top, rows, .. } = &mut chooser.page {
            *top = rows.len().saturating_sub(Chooser::height(self.size));
        }

        self.mode = Mode::Scope(Box::new(chooser));
        self.invalidate_browsing_frame();
    }

    pub(super) fn scope_key(&mut self, mut chooser: Box<Chooser>, key: KeyEvent) {
        use KeyCode::*;
        let Some(data) = &self.data else { return };
        let accept = key.kind == KeyEventKind::Press
            && self.size.0 >= views::MIN_WIDTH
            && self.size.1 >= views::MIN_HEIGHT;

        match &mut chooser.page {
            Page::Location { .. } => self.edit_location(&mut chooser, key, accept),
            Page::Menu | Page::Directory => {
                let editing = chooser.page == Page::Directory;

                match key.code {
                    Esc if editing => {
                        chooser.note = None;
                        chooser.page = Page::Menu;
                    }
                    Esc => {
                        self.mode = Mode::Normal;
                        return;
                    }
                    Enter if accept && !editing && chooser.choice == Choice::Directory => {
                        chooser.note = None;
                        chooser.page = Page::Directory;
                    }
                    Enter if accept && !editing && chooser.choice == Choice::Applications => {
                        self.effects.push(Effect::PreviewApplications);
                    }
                    // A rejected paste must not submit the previous text.
                    Enter if editing && chooser.note.is_some() => {}
                    Enter if accept => match chooser.propose(self, data) {
                        Ok(proposal) => {
                            chooser.note = None;
                            chooser.preview(self, proposal, false);
                            self.invalidate_browsing_frame();
                        }
                        Err(note) => chooser.note = Some(note),
                    },
                    _ if editing => chooser.edit(key),
                    _ => {
                        let choices = self.scope_choices();
                        let index = choices
                            .iter()
                            .position(|&c| c == chooser.choice)
                            .unwrap_or(0);

                        if let Some(i) = scroll_key(&key, index, 1, choices.len() - 1) {
                            chooser.choice = choices[i];
                            chooser.note = None;
                        }
                    }
                }
            }
            Page::Preview {
                proposal,
                scan,
                rows,
                top,
                ..
            } => match key.code {
                Char(c @ ('a' | 'f' | 'x' | '-' | 'C')) if proposal.locations().is_some() => {
                    self.change_locations(&mut chooser, c);
                }
                Esc => {
                    chooser.page = if chooser.choice == Choice::Directory {
                        Page::Directory
                    } else {
                        Page::Menu
                    };
                }
                Right | Tab | BackTab if proposal.locations().is_some_and(|l| !l.can_scan()) => {}
                Left => *scan = false,
                Right => *scan = true,
                Tab | BackTab => *scan = !*scan,
                Enter if accept => {
                    if *scan
                        && let (Some(next), Scope::Applications(active)) =
                            (proposal.locations(), &data.request.scope)
                        && next.same_scope(active)
                    {
                        chooser.note = Some("Already active · A to browse, r rescan".into());
                        self.mode = Mode::Scope(chooser);
                        return;
                    }

                    self.mode = Mode::Normal;

                    if *scan
                        && !self.scanner_lost
                        && !self.provisional()
                        && self.phase == Phase::Browsing
                    {
                        let mut request = (*data.request).clone();
                        request.scope = proposal.scope();
                        self.message = None;
                        self.start_scan(Arc::new(request), Some(proposal.clone()));
                    }

                    return;
                }
                _ => {
                    let page = Chooser::height(self.size);

                    if let Some(i) = scroll_key(&key, *top, page, rows.len().saturating_sub(page)) {
                        *top = i;
                    }
                }
            },
        }

        self.mode = Mode::Scope(chooser);
    }

    fn edit_location(&mut self, chooser: &mut Chooser, key: KeyEvent, accept: bool) {
        let Page::Location { locations, files } = &mut chooser.page else {
            return;
        };

        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter if accept && chooser.note.is_none() => {
                if let Err(error) = self
                    .scope_home
                    .expand(Path::new(&chooser.input))
                    .map_err(|e| e.to_string())
                    .and_then(|path| locations.add(path, *files).map_err(str::to_owned))
                {
                    chooser.note = Some(error);
                    return;
                }
            }
            _ => return chooser.edit(key),
        }

        let proposal = Proposal::Applications(locations.clone());
        chooser.preview(self, proposal, false);
        self.invalidate_browsing_frame();
    }

    fn change_locations(&mut self, chooser: &mut Chooser, action: char) {
        let Page::Preview {
            proposal: Proposal::Applications(locations),
            ..
        } = &chooser.page
        else {
            return;
        };

        let mut locations = locations.clone();

        match action {
            'C' if locations.cache.is_some() => locations.exclude_caches(),
            'C' if locations.full() => {
                chooser.note = Some("64 locations maximum · remove one first".into());
                return;
            }
            'C' => {
                self.effects.push(Effect::IncludeCaches(locations));
                return;
            }
            'x' => locations.clear(),
            '-' => locations.remove_last(),
            'f' if locations.platform != crate::platform::Platform::Linux => return,
            _ => {
                chooser.input.clear();
                chooser.note = None;
                chooser.page = Page::Location {
                    locations,
                    files: action == 'f',
                };
                return;
            }
        }

        chooser.preview(self, Proposal::Applications(locations), false);
        self.invalidate_browsing_frame();
    }
}
