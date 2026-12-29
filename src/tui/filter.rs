//! The Explorer keeps its live size and toggle controls. Both views stage
//! the two age fields together so a half-edited range cannot hide a row.

use super::app::{App, Mode, View, parse_threshold};
use super::state::{Filter, cycle_option};
use crate::classify::{Ecosystem, Kind as Role};
use crate::report::{AgeFilter, AgeSource, format_bytes};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const SIZE: usize = 0;
const OLDER: usize = 7;
const NEWER: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Form {
    field: usize,
    pub(super) minimum: String,
    pub(super) older: String,
    pub(super) newer: String,
    pub(super) source: AgeSource,
    pub(super) error: Option<String>,
}

impl Form {
    pub(super) fn index(&self, view: View) -> usize {
        self.field - first(view)
    }

    pub(super) fn editing_age(&self) -> bool {
        matches!(self.field, OLDER | NEWER)
    }

    pub(super) fn editing_size(&self) -> bool {
        self.field == SIZE
    }

    fn input(&mut self) -> Option<&mut String> {
        match self.field {
            SIZE => Some(&mut self.minimum),
            OLDER => Some(&mut self.older),
            NEWER => Some(&mut self.newer),
            _ => None,
        }
    }

    fn apply(mut self, app: &mut App) {
        let older = (!self.older.is_empty()).then_some(self.older.as_str());
        let newer = (!self.newer.is_empty()).then_some(self.newer.as_str());

        let age = match AgeFilter::parse(older, newer) {
            Ok(age) => age.with_source(self.source),
            Err(error) => {
                self.error = Some(error.to_string());
                app.mode = Mode::Filter(self);
                return;
            }
        };

        app.mode = Mode::Normal;

        if app.view == View::Search {
            app.set_search_age(age);
        } else {
            app.filter.age = age;
            app.refresh_listing();
        }
    }

    fn edit(mut self, app: &mut App, change: impl FnOnce(&mut String)) {
        let Some(text) = self.input() else { return };
        change(text);
        self.error = None;

        if self.editing_size() {
            match parse_threshold(&self.minimum) {
                Ok(value) => {
                    app.filter.min_size = value;
                    app.refresh_listing();
                }
                Err(error) => self.error = Some(error),
            }
        }

        app.mode = Mode::Filter(self);
    }

    pub(super) fn insert(mut self, app: &mut App, s: &str) {
        let Some(text) = self.input() else { return };

        // Never interpret a truncated paste as a valid duration.
        if text.chars().count() + s.chars().count() > 256 {
            self.error = Some("Input too long (maximum 256 characters)".into());
            app.mode = Mode::Filter(self);
            return;
        }

        self.edit(app, |text| text.push_str(s));
    }

    pub(super) fn key(mut self, app: &mut App, key: KeyEvent) {
        use KeyCode::*;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let start = first(app.view);

        match key.code {
            Esc => app.mode = Mode::Normal,
            Enter if self.editing_size() || self.editing_age() => self.apply(app),
            Left | Right if self.editing_age() => {
                self.source = if key.code == Left {
                    AgeSource::Entry
                } else {
                    AgeSource::Tree
                };
                app.mode = Mode::Filter(self);
            }
            Up | BackTab | Down | Tab => {
                self.field = match key.code {
                    Up | BackTab if self.field == start => NEWER,
                    Up | BackTab => self.field - 1,
                    _ if self.field == NEWER => start,
                    _ => self.field + 1,
                };
                app.mode = Mode::Filter(self);
            }
            Char('r') if ctrl => {
                if app.view == View::Explorer {
                    app.filter = Filter {
                        age: app.filter.age,
                        ..Filter::default()
                    };
                    app.refresh_listing();
                }

                app.mode = Mode::Filter(Self {
                    field: self.field,
                    ..Self::default()
                });
            }
            Char('u') if ctrl => self.edit(app, String::clear),
            Backspace => self.edit(app, |s| {
                s.pop();
            }),
            Char(c) if !ctrl && !c.is_control() && self.input().is_some() => {
                self.insert(app, c.encode_utf8(&mut [0; 4]));
            }
            Char(' ') | Enter | Left | Right => self.toggle(app),
            _ => {}
        }
    }

    fn toggle(&self, app: &mut App) {
        let filter = &mut app.filter;

        match self.field {
            1 => filter.kind = filter.kind.next(),
            2 => filter.hide_hidden = !filter.hide_hidden,
            3 => filter.incomplete_only = !filter.incomplete_only,
            4 => {
                filter.ecosystem = cycle_option(filter.ecosystem, Ecosystem::offered(app.platform))
            }
            5 => filter.role = cycle_option(filter.role, Role::ALL),
            6 => filter.unclassified = !filter.unclassified,
            _ => return,
        }

        app.refresh_listing();
    }
}

impl App {
    pub(super) fn open_filters(&mut self) {
        let age = if self.view == View::Search {
            self.search.age
        } else {
            self.filter.age
        };

        self.mode = Mode::Filter(Form {
            field: first(self.view),
            minimum: if self.filter.min_size > 0 {
                format_bytes(self.filter.min_size).replace(' ', "")
            } else {
                String::new()
            },
            older: age.older_than().unwrap_or_default(),
            newer: age.newer_than().unwrap_or_default(),
            source: age.source(),
            error: None,
        });
    }
}

fn first(view: View) -> usize {
    if view == View::Search { OLDER } else { SIZE }
}
