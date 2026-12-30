//! Portable record parsers and the ordered location proposal need no OS.

use super::{Gap, Locations, desktop, plist};
use crate::platform::Platform;
use std::path::{Path, PathBuf};

const DESKTOP: &str = "[Desktop Entry]\nName=Atlas\nType=Application\n";
const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Atlas</string>
<key>CFBundleIdentifier</key><string>org.example.Atlas</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleDisplayName</key><string>Atlas &amp; Co</string>
<key>Extra</key><array><dict><key>CFBundleIdentifier</key><string>other</string></dict></array>
</dict></plist>"#;

#[test]
fn only_top_level_typed_xml_fields_can_bind_a_main_file() {
    let bundle = plist::parse(XML, &|| false).unwrap();
    assert_eq!(bundle.name.as_deref(), Some("Atlas & Co"));
    assert_eq!(bundle.executable, "Atlas");
    assert_eq!(bundle.identifier, "org.example.Atlas");
    let typed = XML.replace(
        "<array>",
        "<array><data>QUI=</data><date>2024-02-29T23:59:59Z</date>",
    );
    assert!(plist::parse(&typed, &|| false).is_ok());

    for (needle, replacement, expected) in [
        ("APPL", "BNDL", Gap::Package),
        ("org.example.Atlas", "org..Atlas", Gap::Identifier),
        ("org.example.Atlas", "", Gap::Identifier),
        ("org.example.Atlas", "/app", Gap::Identifier),
        (">Atlas<", ">..<", Gap::Executable),
        (">Atlas<", ">bin/Atlas<", Gap::Executable),
        ("<string>APPL</string>", "<true/>", Gap::Xml),
        ("<key>Extra", "<key>CFBundleExecutable", Gap::Ambiguous),
        ("<key>Extra", "<key>CFBundleIdentifier", Gap::Ambiguous),
        ("</plist>", "", Gap::Xml),
        ("<array>", "<array>unexpected", Gap::Xml),
        ("<array>", "<array><data>bad!</data>", Gap::Xml),
        (
            "<array>",
            "<array><date>2023-02-29T12:00:00Z</date>",
            Gap::Xml,
        ),
        (
            "<string>Atlas</string>",
            "<string>At<!-- comment -->las</string>",
            Gap::Xml,
        ),
        ("<?xml", "<?xml version=\"1.0\"?><?xml", Gap::Xml),
        ("UTF-8", "UTF-16", Gap::Xml),
    ] {
        let text = XML.replacen(needle, replacement, 1);
        assert_eq!(
            plist::parse(&text, &|| false).unwrap_err(),
            expected,
            "{needle} → {replacement}"
        );
    }
}

#[test]
fn plist_rejects_resource_declarations_custom_entities_and_deep_input() {
    let (_, body) = XML.split_once("\n<plist").unwrap();

    for prefix in [
        "<!DOCTYPE plist SYSTEM \"file:///unused\">",
        "<!DOCTYPE plist [<!ENTITY custom \"org.example.Atlas\">]>",
        "<!DOCTYPE plist [<!ENTITY custom SYSTEM \"file:///unused\">]>",
        "<?bad instruction?>",
    ] {
        let text = format!("{prefix}<plist{body}");
        assert_eq!(plist::parse(&text, &|| false).unwrap_err(), Gap::Xml);
    }

    let deep = XML
        .replace("<array>", &"<array>".repeat(34))
        .replace("</array>", &"</array>".repeat(34));
    assert_eq!(plist::parse(&deep, &|| false).unwrap_err(), Gap::Structure);
    assert_eq!(
        plist::parse("bplist00", &|| false).unwrap_err(),
        Gap::Binary
    );
    assert_eq!(plist::parse(XML, &|| true).unwrap_err(), Gap::Stopped);
}

#[test]
fn desktop_group_order_boolean_keys_and_literal_arguments_are_conservative() {
    let text = format!("{DESKTOP}Exec = /chosen/Atlas\n[Desktop Action Test]\nExec=/other\n");
    let entry = desktop::parse(&text, &|| false).unwrap().unwrap();
    assert_eq!(entry.path(), Ok("/chosen/Atlas"));

    for command in [
        "atlas",
        "./atlas",
        "~/atlas",
        "/a/b --flag",
        "/a/b %f",
        "/a/b%U",
        "/a/b%%",
        "\"/a/b\"",
        "/a/b\\s",
        "/a/../b",
        "/a/./b",
        "//a",
        "/a//b",
        "/a/b/",
        "/$HOME/b",
        "/a;b",
        "/a/b=",
        "/a/b ",
        "/a/b\t",
        "",
    ] {
        let text = format!("{DESKTOP}Exec={command}\n");
        let entry = desktop::parse(&text, &|| false).unwrap().unwrap();
        assert_eq!(entry.path(), Err(Gap::Exec), "{command:?}");
    }

    let valid = format!("{DESKTOP}Exec=/a/b\n");

    for (extra, reason) in [
        ("Hidden=true", Gap::Hidden),
        ("DBusActivatable=true", Gap::Dbus),
        ("Hidden=1", Gap::Desktop),
        ("NoDisplay=True", Gap::Desktop),
        ("Exec=/a/b", Gap::Ambiguous),
        ("[Desktop Entry]", Gap::Ambiguous),
        ("OnlyShowIn=One;\nNotShowIn=One;", Gap::Ambiguous),
        ("Exec[fr]=/different", Gap::Desktop),
        ("Type=Application", Gap::Ambiguous),
        ("Name=Another", Gap::Ambiguous),
    ] {
        let text = format!("{valid}{extra}");
        assert_eq!(
            desktop::parse(&text, &|| false).and_then(|v| v.unwrap().path().map(drop)),
            Err(reason),
            "{extra}"
        );
    }

    assert!(
        desktop::parse("[Desktop Entry]\nType=Link\n", &|| false)
            .unwrap()
            .is_none()
    );
    assert_eq!(desktop::parse(&valid, &|| true).unwrap_err(), Gap::Stopped);
    let visibility = format!("{valid}OnlyShowIn=One;\nNotShowIn=Two;\nName[fr]=Deux\n");
    let entry = desktop::parse(&visibility, &|| false).unwrap().unwrap();
    assert_eq!(entry.menu_visible(Some("One:Two")), Some(true));
    assert_eq!(entry.menu_visible(Some("Two:One")), Some(false));
    assert_eq!(entry.menu_visible(Some("")), Some(false));
    assert_eq!(entry.menu_visible(None), None);
    assert_eq!(
        desktop::parse("[Desktop Entry]\nHidden=true", &|| false).unwrap_err(),
        Gap::Hidden
    );
}

#[test]
fn proposals_never_resolve_relative_locations_against_the_project() {
    let linux = Locations::suggested(Platform::Linux, None, &|key| {
        Some(
            match key {
                "XDG_DATA_HOME" => "relative",
                _ => "relative::/first:/second",
            }
            .into(),
        )
    });
    assert_eq!(
        &*linux.paths,
        &[
            PathBuf::from("/first/applications"),
            "/second/applications".into()
        ]
    );
    let mac = Locations::suggested(Platform::Darwin, Some(Path::new("/user")), &|_| None);
    assert_eq!(
        &*mac.paths,
        &[PathBuf::from("/Applications"), "/user/Applications".into()]
    );
    let mut edited = linux;
    edited.add("/files".into(), true).unwrap();
    edited.remove_last();
    assert!(edited.revised(None, &|_| None).is_some());
    edited.clear();

    for path in ["", "relative", "/a/../b", "/a/./b", "/a/\0b"] {
        assert!(edited.add(path.into(), false).is_err());
    }

    edited.add("/bin".into(), true).unwrap();
    assert!(!edited.can_scan());
    edited.add("/source".into(), false).unwrap();
    assert!(edited.can_scan());
    assert_eq!(edited.role(0), "Desktop");
    assert_eq!(edited.role(1), "Files");
    assert!(
        edited
            .revised(None, &|_| panic!("custom locations are frozen"))
            .is_none()
    );
}
