//! Freedesktop declarations. Parse only the main group and deliberately
//! have no command-line interpreter or executable search.

use super::Gap;
use std::collections::BTreeSet;

const MAX_LINES: usize = 8192;

#[derive(Debug, Default)]
pub(crate) struct Entry {
    pub name: Option<String>,
    pub hidden: bool,
    pub no_display: bool,
    pub only_show_in: Option<String>,
    pub not_show_in: Option<String>,
    pub dbus: bool,
    pub try_exec: bool,
    pub target: Option<String>,
    pub godot_command: bool,
    pub flatpak: bool,
}

impl Entry {
    pub(super) fn path(&self) -> Result<&str, Gap> {
        if self.hidden {
            return Err(Gap::Hidden);
        }

        if self.dbus {
            return Err(Gap::Dbus);
        }

        self.target.as_deref().ok_or(Gap::Exec)
    }

    /// Visibility restricts a menu entry, never the evidence for a file.
    /// The first matching desktop in the session order wins.
    pub(crate) fn menu_visible(&self, current: Option<&str>) -> Option<bool> {
        if self.hidden || self.no_display {
            return Some(false);
        }

        let current = current?;

        if current.len() > 4096 || current.split(':').count() > 32 {
            return None;
        }

        for desktop in current.split(':').filter(|s| !s.is_empty()) {
            let matches = |list: &str| list.split(';').any(|name| name == desktop);

            if self.only_show_in.as_deref().is_some_and(matches) {
                return Some(true);
            }

            if self.not_show_in.as_deref().is_some_and(matches) {
                return Some(false);
            }
        }

        Some(self.only_show_in.is_none())
    }
}

pub(super) fn parse(text: &str, stop: &dyn Fn() -> bool) -> Result<Option<Entry>, Gap> {
    let mut entry = Entry::default();
    let mut groups = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut main = false;
    let mut kind = None;

    for (i, raw) in text.lines().enumerate() {
        if stop() {
            return Err(Gap::Stopped);
        }

        if i >= MAX_LINES || raw.len() > 16_384 {
            return Err(Gap::Structure);
        }

        if raw.contains(['\0', '\r']) {
            return Err(Gap::Desktop);
        }

        let line = raw.trim_start_matches([' ', '\t']);

        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if line.starts_with('[') {
            let group = line.trim_end_matches([' ', '\t']);

            if !group.ends_with(']')
                || group.len() < 3
                || group[1..group.len() - 1].contains(['[', ']'])
            {
                return Err(Gap::Desktop);
            }

            main = group == "[Desktop Entry]";

            if !main && groups.is_empty() {
                return Err(Gap::Desktop);
            }

            if !groups.insert(group) {
                return Err(Gap::Ambiguous);
            }

            continue;
        }

        if groups.is_empty() {
            return Err(Gap::Desktop);
        }

        if !main {
            continue;
        }

        let (key, value) = line.split_once('=').ok_or(Gap::Desktop)?;
        let key = key.trim_end_matches([' ', '\t']);
        let value = value.trim_start_matches([' ', '\t']);

        if !valid_key(key) {
            return Err(Gap::Desktop);
        }

        if !keys.insert(key) {
            return Err(Gap::Ambiguous);
        }

        match key {
            "Type" => kind = Some(value),
            "Name" => entry.name = Some(display_name(value)?),
            "Hidden" => entry.hidden = boolean(value)?,
            "NoDisplay" => entry.no_display = boolean(value)?,
            "OnlyShowIn" => entry.only_show_in = Some(desktops(value)?),
            "NotShowIn" => entry.not_show_in = Some(desktops(value)?),
            "DBusActivatable" => entry.dbus = boolean(value)?,
            "TryExec" => entry.try_exec = true,
            "Exec" if literal(value) => entry.target = Some(value.into()),
            "Exec" if value == "godot %f" => entry.godot_command = true,
            "X-Flatpak" | "X-Flatpak-RenamedFrom" => entry.flatpak = true,
            _ => {}
        }
    }

    if let (Some(only), Some(except)) = (&entry.only_show_in, &entry.not_show_in) {
        let allowed: BTreeSet<_> = only.split(';').filter(|s| !s.is_empty()).collect();
        if except.split(';').any(|name| allowed.contains(name)) {
            return Err(Gap::Ambiguous);
        }
    }

    match kind {
        Some("Application") => Ok(Some(entry)),
        None if entry.hidden => Err(Gap::Hidden),
        Some("Directory" | "Link") => Ok(None),
        _ => Err(Gap::Desktop),
    }
}

fn valid_key(key: &str) -> bool {
    let name = match key.split_once('[') {
        None => key,
        Some((name, locale)) => {
            let Some(locale) = locale.strip_suffix(']') else {
                return false;
            };

            if locale.is_empty()
                || !locale
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.@".contains(&b))
                || matches!(
                    name,
                    "Type"
                        | "Hidden"
                        | "NoDisplay"
                        | "OnlyShowIn"
                        | "NotShowIn"
                        | "DBusActivatable"
                        | "Exec"
                        | "TryExec"
                )
            {
                return false;
            }

            name
        }
    };

    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn desktops(value: &str) -> Result<String, Gap> {
    if value.len() > 4096 {
        return Err(Gap::Structure);
    }

    if value.contains('\\') || value.chars().any(char::is_control) {
        return Err(Gap::Desktop);
    }

    Ok(value.to_owned())
}

fn boolean(value: &str) -> Result<bool, Gap> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Gap::Desktop),
    }
}

fn literal(value: &str) -> bool {
    value.len() <= 4096
        && value.starts_with('/')
        && value[1..].split('/').all(|s| !matches!(s, "" | "." | ".."))
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "\"'\\><~|&;$*?#()`%=".contains(c))
}

fn display_name(value: &str) -> Result<String, Gap> {
    if value.len() > 4096 {
        return Err(Gap::Structure);
    }

    let mut out = String::new();
    let mut chars = value.chars();

    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(match chars.next() {
                Some('s') => ' ',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('\\') => '\\',
                _ => return Err(Gap::Desktop),
            });
        } else {
            out.push(c);
        }
    }

    Ok(out)
}
