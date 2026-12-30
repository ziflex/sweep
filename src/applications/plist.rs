//! A deliberately small XML property-list profile. Only the outer dictionary
//! declares the bundle. Nested keys cannot supply or override its fields.

use super::Gap;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::BTreeSet;

const MAX_DEPTH: usize = 32;
const MAX_NODES: u32 = 16_384;
const APPLE_DTD: &str = r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#;

#[derive(Debug)]
pub(crate) struct Bundle {
    pub name: Option<String>,
    pub identifier: String,
    pub executable: String,
}

pub(super) fn parse(text: &str, stop: &dyn Fn() -> bool) -> Result<Bundle, Gap> {
    if text.starts_with("bplist") {
        return Err(Gap::Binary);
    }

    let xml = prolog(text)?;

    // Plist values have no attributes. Bound markup before the general
    // XML parser can accumulate namespaces or a long list of attributes.
    for token in xml.split('<').skip(1) {
        if stop() {
            return Err(Gap::Stopped);
        }

        let (tag, _) = token.split_once('>').ok_or(Gap::Xml)?;

        if tag.starts_with(['?', '!']) && !tag.starts_with("!--") && !tag.starts_with("![CDATA[") {
            return Err(Gap::Xml);
        }

        if tag.len() > 1024 || tag.matches('=').count() > 1 {
            return Err(Gap::Structure);
        }

        if tag.contains("xmlns") && !tag.starts_with('!') {
            return Err(Gap::Xml);
        }
    }

    let options = ParsingOptions {
        allow_dtd: false,
        entity_resolver: None,
        nodes_limit: MAX_NODES,
    };
    let doc = Document::parse_with_options(xml, options).map_err(|error| match error {
        roxmltree::Error::NodesLimitReached => Gap::Structure,
        _ => Gap::Xml,
    })?;
    let root = doc.root_element();

    if !root.has_tag_name("plist")
        || root
            .attributes()
            .any(|a| a.namespace().is_some() || a.name() != "version" || a.value() != "1.0")
        || doc
            .descendants()
            .any(|n| n.is_pi() || n.tag_name().namespace().is_some())
    {
        return Err(Gap::Xml);
    }

    let mut roots = elements(root)?;
    let dict = roots
        .next()
        .filter(|n| n.has_tag_name("dict"))
        .ok_or(Gap::Xml)?;

    if roots.next().is_some() {
        return Err(Gap::Xml);
    }

    let mut fields = Fields::default();
    fields.value(dict, 0, stop)?;
    fields.bundle()
}

// Accept the conventional plist declaration as a literal marker. Never
// pass a DTD, external identifier or custom entity to the parser.
fn prolog(text: &str) -> Result<&str, Gap> {
    let mut xml = text.strip_prefix('\u{feff}').unwrap_or(text);

    if xml.starts_with("<?xml") {
        let (header, body) = xml.split_once("?>").ok_or(Gap::Xml)?;

        if header.len() > 128 || header.contains(['\x0b', '\x0c']) {
            return Err(Gap::Xml);
        }

        let declaration = header.split_ascii_whitespace().collect::<Vec<_>>();
        let valid = matches!(
            declaration.as_slice(),
            ["<?xml", "version=\"1.0\"" | "version='1.0'"]
                | [
                    "<?xml",
                    "version=\"1.0\"" | "version='1.0'",
                    "encoding=\"UTF-8\""
                        | "encoding='UTF-8'"
                        | "encoding=\"utf-8\""
                        | "encoding='utf-8'"
                ]
        );

        if !valid {
            return Err(Gap::Xml);
        }

        xml = body;
    }

    let xml = xml.trim_start_matches([' ', '\t', '\r', '\n']);
    Ok(xml.strip_prefix(APPLE_DTD).unwrap_or(xml))
}

#[derive(Default)]
struct Fields<'a> {
    package: Option<&'a str>,
    identifier: Option<&'a str>,
    executable: Option<&'a str>,
    name: Option<&'a str>,
    display: Option<&'a str>,
}

impl<'a> Fields<'a> {
    fn value(
        &mut self,
        node: Node<'a, '_>,
        depth: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Gap> {
        if stop() {
            return Err(Gap::Stopped);
        }

        if depth > MAX_DEPTH {
            return Err(Gap::Structure);
        }

        if node.attributes().len() != 0 {
            return Err(Gap::Xml);
        }

        match node.tag_name().name() {
            "dict" => {
                let mut children = elements(node)?;
                let mut keys = BTreeSet::new();

                while let Some(key) = children.next() {
                    if !key.has_tag_name("key") || key.attributes().len() != 0 {
                        return Err(Gap::Xml);
                    }

                    let key = scalar(key)?;

                    if !keys.insert(key) {
                        return Err(Gap::Ambiguous);
                    }

                    let value = children.next().ok_or(Gap::Xml)?;
                    self.value(value, depth + 1, stop)?;

                    if depth == 0 {
                        self.record(key, value)?;
                    }
                }
            }
            "array" => {
                for item in elements(node)? {
                    self.value(item, depth + 1, stop)?;
                }
            }
            "true" | "false" if !node.has_children() => {}
            "integer" if scalar(node)?.trim().parse::<i128>().is_ok() => {}
            "real"
                if scalar(node)?
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(f64::is_finite) => {}
            "date" if valid_date(scalar(node)?) => {}
            "data" if valid_data(scalar(node)?) => {}
            "string" => {
                scalar(node)?;
            }
            _ => return Err(Gap::Xml),
        }

        Ok(())
    }

    fn record(&mut self, key: &str, value: Node<'a, '_>) -> Result<(), Gap> {
        let field = match key {
            "CFBundlePackageType" => &mut self.package,
            "CFBundleIdentifier" => &mut self.identifier,
            "CFBundleExecutable" => &mut self.executable,
            "CFBundleDisplayName" => &mut self.display,
            "CFBundleName" => &mut self.name,
            _ => return Ok(()),
        };

        if !value.has_tag_name("string") {
            return Err(Gap::Xml);
        }

        let text = scalar(value)?;

        if text.len() > 4096 {
            return Err(Gap::Structure);
        }

        *field = Some(text);
        Ok(())
    }

    fn bundle(self) -> Result<Bundle, Gap> {
        if self.package != Some("APPL") {
            return Err(Gap::Package);
        }

        let identifier = self
            .identifier
            .filter(|id| {
                id.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            })
            .ok_or(Gap::Identifier)?;
        let executable = self
            .executable
            .filter(|s| {
                !s.trim().is_empty()
                    && !matches!(*s, "." | "..")
                    && !s.contains('/')
                    && !s.chars().any(char::is_control)
            })
            .ok_or(Gap::Executable)?;

        Ok(Bundle {
            identifier: identifier.into(),
            executable: executable.into(),
            name: self
                .display
                .or(self.name)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned),
        })
    }
}

// Check the shape of ignored values without decoding or storing a payload.
fn valid_data(value: &str) -> bool {
    let mut length = 0;
    let mut padding = 0;

    for b in value.bytes().filter(|b| !b.is_ascii_whitespace()) {
        match b {
            b'=' if padding < 2 => padding += 1,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' if padding == 0 => {}
            _ => return false,
        }

        length += 1;
    }

    length % 4 == 0
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();

    if bytes.len() != 20 || !value.is_ascii() {
        return false;
    }

    let mut parts = [0u16; 6];
    let mut start = 0;

    for ((end, sep), part) in [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'Z'),
    ]
    .into_iter()
    .zip(&mut parts)
    {
        if bytes[end] != sep || !bytes[start..end].iter().all(u8::is_ascii_digit) {
            return false;
        }

        let Ok(n) = value[start..end].parse() else {
            return false;
        };
        *part = n;
        start = end + 1;
    }

    let [year, month, day, hour, minute, second] = parts;

    let days = match month {
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };

    (1..=days).contains(&day) && hour < 24 && minute < 60 && second < 60
}

fn elements<'a, 'input: 'a>(
    node: Node<'a, 'input>,
) -> Result<impl Iterator<Item = Node<'a, 'input>>, Gap> {
    if node
        .children()
        .any(|n| n.is_text() && !n.text().unwrap_or_default().trim().is_empty())
    {
        return Err(Gap::Xml);
    }

    Ok(node.children().filter(Node::is_element))
}

fn scalar<'a>(node: Node<'a, '_>) -> Result<&'a str, Gap> {
    let mut children = node.children();

    match (children.next(), children.next()) {
        (None, None) => Ok(""),
        (Some(text), None) if text.is_text() => Ok(text.text().unwrap_or_default()),
        _ => Err(Gap::Xml),
    }
}
