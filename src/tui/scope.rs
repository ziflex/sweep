//! The scope chooser works entirely from the installed scan. Keep the
//! native paths separate from the wrapped, terminal-safe preview rows.

use super::app::{App, Loaded, Mode, Msg, Phase, scroll_key};
use super::driver::Scope;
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
}

impl Choice {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Defaults => "Default targets",
            Self::Home => "Home",
            Self::Directory => "Directory…",
            Self::Previous => "Previous paths",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proposal {
    pub choice: Choice,
    pub roots: Arc<[PathBuf]>,
}

impl Proposal {
    fn scope(&self) -> Scope {
        match self.choice {
            Choice::Defaults => Scope::Defaults,
            Choice::Home => Scope::Home(self.roots[0].clone()),
            Choice::Directory | Choice::Previous => Scope::Paths(self.roots.to_vec()),
        }
    }

    pub(super) fn title(&self) -> String {
        match self.choice {
            Choice::Defaults | Choice::Home => self.choice.label().into(),
            _ if self.roots.len() == 1 => "Selected path".into(),
            _ => format!("Selected paths ({})", self.roots.len()),
        }
    }

    // A failed root can have a tree and metadata but no listing. An empty
    // committed directory is usable, as is a listing with a readable prefix.
    pub(super) fn check(&self, result: &ScanResult) -> Result<(), &'static str> {
        let roots = result.roots();

        if self.roots.is_empty()
            || !self
                .roots
                .iter()
                .map(|p| p.as_os_str())
                .eq(roots.iter().map(|r| r.requested.as_os_str()))
        {
            return Err("Unexpected scan locations");
        }

        if self.choice == Choice::Directory {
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
        let roots: Vec<PathBuf> = match self.choice {
            Choice::Defaults => {
                app.scope_home.require().map_err(|e| e.to_string())?;
                // Context anchors (e.g. personal folders) belong only to
                // classification. They must never become traversal roots.
                let ids = crate::targets::registry_ids(app.platform);
                data.locations
                    .locations()
                    .targets
                    .iter()
                    .filter(|(id, _, _)| ids.contains(id))
                    .map(|(_, bytes, _)| PathBuf::from(OsStr::from_bytes(bytes)))
                    .collect()
            }
            Choice::Home => vec![
                app.scope_home
                    .require()
                    .map_err(|e| e.to_string())?
                    .to_owned(),
            ],
            Choice::Directory => {
                let path = app
                    .scope_home
                    .expand(Path::new(&self.input))
                    .map_err(|e| e.to_string())?;

                if !path.is_absolute() {
                    return Err("Use an absolute path, ~ or ~/…".into());
                }

                vec![path]
            }
            Choice::Previous => app.previous_paths.clone(),
        };

        let proposal = Proposal {
            choice: self.choice,
            roots: roots.into(),
        };

        if proposal.scope() == data.request.scope {
            return Err("Already active · close and r to rescan".into());
        }

        Ok(proposal)
    }

    fn preview(&mut self, app: &App, proposal: Proposal, revised: bool) {
        let scan = !revised && app.selection.set.is_empty() && app.review.selected() == 0;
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
        *rows = proposal
            .roots
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                let path = text::display(p.as_os_str().as_bytes());
                views::details::wrap(&format!("{}. {path}", i + 1), width)
            })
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
        if self.page != Page::Directory {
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
        ];

        if self.previous_paths.is_empty() {
            &ALL[..3]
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
        chooser.preview(
            self,
            Proposal {
                choice: Choice::Defaults,
                roots,
            },
            true,
        );
        self.mode = Mode::Scope(Box::new(chooser));
    }

    pub(super) fn scope_key(&mut self, mut chooser: Box<Chooser>, key: KeyEvent) {
        use KeyCode::*;
        let Some(data) = &self.data else { return };
        let accept = key.kind == KeyEventKind::Press
            && self.size.0 >= views::MIN_WIDTH
            && self.size.1 >= views::MIN_HEIGHT;

        match &mut chooser.page {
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
                Esc => {
                    chooser.page = if chooser.choice == Choice::Directory {
                        Page::Directory
                    } else {
                        Page::Menu
                    };
                }
                Left => *scan = false,
                Right => *scan = true,
                Tab | BackTab => *scan = !*scan,
                Enter if accept => {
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
}
