//! An inspection mode over precomputed evidence. No mark or removal messages
//! are accepted here, including when Details occupies only part of the screen.

mod caches;
mod model;
pub use model::Index;

use super::app::{App, Cursor, Mode, Phase, View, scroll_key};
use super::visit::Origin;
use super::{Scope, views};
use model::Item;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;

const REFERENCES_PER_PAGE: usize = 8;
const HELP: &[&str] = &[
    "Applications · read-only",
    "↑↓ or j/k move · PgUp / PgDn page · Home / End",
    "S reverses allocated size. Unknowns stay last. Observed folders are separate from verified bundles.",
    "C opens Caches. Enable Include caches with C in O → Applications… before scanning.",
    "Inspect the possible match and its sources. Enter reveals only a measured path. Esc returns to Caches.",
    "In Explorer, Space marks exactly the chosen entry. Check all marks in 4 Selection before W. A parent mark includes its contents.",
    "Removing files may disrupt running apps. They may reappear.",
    "i opens Details. ↑↓ scroll. [ ] page through sources.",
    "Enter reveals the exact measured entry in Explorer. An unresolved launcher opens its explanation. Esc returns.",
    "c shows the locations checked and any gaps.",
    "r rescans the same locations. Ctrl+C cancels.",
    "Esc leaves the list. A reopens it in this scope. O in ordinary browsing chooses new locations.",
    "1–7 open the usual views. Space and W do nothing here.",
    "The size of one Linux file cannot establish the size of the installation. No launcher is executed.",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    List,
    Details,
    Caches,
    Coverage,
    Help,
}

#[derive(Debug, Default)]
pub(super) struct Browser {
    pub index: Option<Arc<Index>>,
    pub page: Page,
    pub cursor: Cursor,
    pub ascending: bool,
    pub lines: Vec<String>,
    pub scroll: usize,
    pub confirming: bool,
    origin: Option<Box<Origin>>,
    previous: Option<(Page, usize)>,
    source: usize,
}

impl Browser {
    pub fn visiting(&self) -> bool {
        self.origin.is_some()
    }

    pub fn item(&self, position: usize) -> Option<&Item> {
        let index = self.index.as_ref()?;

        let id = if self.ascending {
            *index.ascending.get(position)?
        } else {
            position
        };

        index.rows.get(id)
    }

    pub fn current(&self) -> Option<&Item> {
        self.item(self.cursor.index)
    }

    pub fn cache_entry(&self) -> Option<crate::storage::NodeId> {
        self.current()?.cache.as_ref()?.panel.entry
    }

    pub fn multiple_cache_sources(&self) -> bool {
        self.current()
            .and_then(|row| row.cache.as_ref())
            .is_some_and(|link| link.panel.sources.len() > 1)
    }

    pub fn height(size: (u16, u16)) -> usize {
        usize::from(size.1.saturating_sub(4)).max(1)
    }

    pub fn panel_width(width: u16, page: Page) -> u16 {
        if page == Page::Details && width >= 120 {
            width / 2
        } else {
            width
        }
    }

    fn layout(&mut self, size: (u16, u16)) {
        let Some(index) = &self.index else { return };
        let height = Self::height(size);
        let width = usize::from(Self::panel_width(size.0, self.page)).saturating_sub(3);
        self.cursor.clamp(index.rows.len(), height);

        let mut lines = Vec::new();
        let mut push = |line: &str| lines.extend(views::details::wrap(line, width));

        match self.page {
            Page::List => {}
            Page::Help => {
                for line in HELP {
                    push(line);
                }
            }
            Page::Caches => {
                if let Some(row) = self.current() {
                    index.cache_lines(row, self.source, push);
                }
            }
            Page::Coverage => {
                for line in &index.coverage {
                    push(line);
                }
            }
            Page::Details => {
                let Some(row) = self.current() else { return };
                let first = self.source * REFERENCES_PER_PAGE;
                let end = (first + REFERENCES_PER_PAGE).min(row.references.len());

                for line in &row.details {
                    push(line);
                }

                if row.references.len() > REFERENCES_PER_PAGE {
                    push(&format!(
                        "Sources {}–{end} of {} · [ ] page",
                        first + 1,
                        row.references.len()
                    ));
                }

                for reference in &row.references[first..end] {
                    push("");

                    for line in reference {
                        push(line);
                    }
                }
            }
        }

        self.scroll = self.scroll.min(lines.len().saturating_sub(height));
        self.lines = lines;
    }

    fn change_source(&mut self, key: char, size: (u16, u16)) {
        let Some(row) = self.current() else { return };

        let last = if self.page == Page::Caches {
            let Some(link) = &row.cache else { return };
            link.panel.sources.len().saturating_sub(1)
        } else {
            row.references.len().saturating_sub(1) / REFERENCES_PER_PAGE
        };

        self.source = if key == '[' {
            self.source.saturating_sub(1)
        } else {
            (self.source + 1).min(last)
        };
        self.scroll = 0;
        self.layout(size);
    }

    fn show(&mut self, page: Page, size: (u16, u16)) {
        self.page = page;
        self.scroll = 0;
        self.source = match page {
            Page::Caches => self
                .current()
                .and_then(|row| row.cache.as_ref())
                .map_or(0, |link| link.source),
            _ => 0,
        };
        self.layout(size);
    }
}

impl App {
    pub(super) fn open_applications(&mut self) {
        if self.provisional() || self.switching.is_some() || self.diagnostics.visiting() {
            return;
        }

        if self.applications.visiting() {
            self.return_to_applications();
        } else if self.applications.index.is_some() {
            self.mode = Mode::Applications;
            self.applications.show(Page::List, self.size);
        }
    }

    pub(super) fn resize_applications(&mut self) {
        if self.applications.index.is_some() {
            self.applications.layout(self.size);
        }
    }

    pub(super) fn invalidate_applications(&mut self) {
        if self.mode == Mode::Applications || self.applications.confirming {
            self.mode = Mode::Normal;
        }

        self.applications = Browser::default();
    }

    pub(super) fn return_to_applications(&mut self) {
        if let Some(origin) = self.applications.origin.take() {
            self.end_visit(*origin, Mode::Applications);

            if self.applications.page == Page::Caches {
                self.applications.layout(self.size);
            } else {
                self.applications.show(Page::List, self.size);
            }
        }
    }

    pub(super) fn applications_key(&mut self, k: KeyEvent) {
        use KeyCode::*;

        let state = &mut self.applications;
        let Some(index) = &state.index else { return };
        let page = state.page;
        let height = Browser::height(self.size);

        if page == Page::List {
            let len = index.rows.len();

            if let Some(i) = scroll_key(&k, state.cursor.index, height, len.saturating_sub(1)) {
                state.cursor.set(i, len, height);
                return;
            }
        } else if let Some(n) = scroll_key(
            &k,
            state.scroll,
            height,
            state.lines.len().saturating_sub(height),
        ) {
            state.scroll = n;
            return;
        }

        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return;
        }

        match k.code {
            Esc | Left | Backspace | Char('q' | 'h' | 'A') => {
                if let Some((prior, scroll)) = state.previous.take() {
                    state.page = prior;
                    state.scroll = scroll;
                    state.layout(self.size);
                } else if page != Page::List {
                    state.show(Page::List, self.size);
                } else {
                    self.mode = Mode::Normal;
                }
            }
            Char('?') if page != Page::Help => {
                state.previous = Some((page, state.scroll));
                state.page = Page::Help;
                state.scroll = 0;
                state.layout(self.size);
            }
            Char('?') | Enter if page == Page::Help => {
                let (prior, scroll) = state.previous.take().unwrap_or_default();
                state.page = prior;
                state.scroll = scroll;
                state.layout(self.size);
            }
            _ if page == Page::Help => {}
            Char('C') if page == Page::Caches => state.show(Page::List, self.size),
            Char('C') if state.current().is_some() => state.show(Page::Caches, self.size),
            Char('c') if page == Page::Coverage => state.show(Page::List, self.size),
            Char('c') => state.show(Page::Coverage, self.size),
            Char('i' | 'I') if page == Page::Details => state.show(Page::List, self.size),
            Char('i' | 'I')
                if matches!(page, Page::List | Page::Caches) && state.current().is_some() =>
            {
                state.show(Page::Details, self.size);
            }
            Char(key @ ('[' | ']')) if matches!(page, Page::Details | Page::Caches) => {
                state.change_source(key, self.size);
            }
            Char('s' | 'S') if page == Page::List => {
                state.ascending = !state.ascending;
                state.cursor = Cursor::default();
            }
            Enter | Right | Char('l') if page != Page::Coverage => {
                let Some(row) = state.current() else { return };

                let id = if page == Page::Caches {
                    let Some(cache) = state.cache_entry() else {
                        return;
                    };
                    cache
                } else if let Some(id) = row.entry {
                    id
                } else {
                    state.show(Page::Details, self.size);
                    return;
                };

                let Some(data) = &self.data else { return };

                if let Scope::Applications(locations) = &data.request.scope
                    && index.matches(&data.result, locations)
                    && !data.projection.active()
                {
                    self.applications.origin = self.begin_visit();
                    self.goto(id);
                }
            }
            Char('r') if self.phase == Phase::Browsing => {
                self.request_rescan(self.request.clone());
                self.applications.confirming = matches!(self.mode, Mode::Confirm(_));
            }
            Char(c @ '1'..='7') => {
                self.mode = Mode::Normal;
                self.switch_view(View::ALL[c as usize - '1' as usize]);
            }
            Tab | BackTab => {
                self.mode = Mode::Normal;
                self.cycle_view(k.code == Tab);
            }
            _ => {}
        }
    }
}
