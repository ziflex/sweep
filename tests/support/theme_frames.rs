//! One synthetic scan, rendered through the production views for every theme.
//! Use the private fake manual worker so even confirmation is fixture-only.
use super::*;
use crate::tui::{Theme, screen_text};
use ratatui::{
    buffer::Buffer,
    style::{Color, Color::*, Modifier},
};

fn sample() -> Case {
    let fs = Arc::new(MemFs::new());
    for (name, mb) in [
        ("target/debug/app", 8000),
        ("node_modules/package/index.js", 4600),
        ("cache/data", 2600),
        ("build/app", 1600),
        ("artifacts/archive", 900),
        ("dist/app.js", 550),
        ("vendor/lib", 450),
        ("logs/errors.log", 240),
        ("archive.zip", 180),
        ("assets/banner.png", 90),
        ("docs/index.md", 40),
        ("src/lib.rs", 10),
        ("notes.txt", 2),
        ("名前.txt", 1),
    ] {
        fs.file(&format!("/r/{name}"), mb * 1_000_000, mb * 1_000_000);
    }
    fs.mkdir_all("/r/cache/denied")
        .fail_open("/r/cache/denied", libc::EACCES)
        .file("/r/target/CACHEDIR.TAG", 0, 0)
        .file("/r/Cargo.toml", 110, 4096)
        .file("/r/tab\there", 10, 512);
    let mut c = fixture_case(fs, Behavior::Fail(0), false);
    assert!(c.t.settle());
    c.t.resize(80, 24);
    c
}

fn luminance(c: Color) -> f64 {
    let Rgb(r, g, b) = c else {
        panic!("unresolved RGB cell {c:?}")
    };
    let channel = |n: u8| {
        let v = f64::from(n) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn inspect(theme: Theme, b: &Buffer) {
    for (i, cell) in b.content.iter().enumerate() {
        if theme == Theme::Mono {
            assert_eq!((cell.fg, cell.bg), (Reset, Reset));
        } else if theme == Theme::Terminal {
            assert_eq!(cell.bg, Reset);
            assert!(!matches!(cell.fg, Rgb(..)));
        } else {
            assert!(!cell.modifier.intersects(Modifier::REVERSED | Modifier::DIM));
            let (a, b) = (luminance(cell.fg), luminance(cell.bg));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "{theme:?} cell {i} {cell:?} contrast {ratio}");
        }
    }
}

// Optional structured output for the documentation captures. No terminal
// emulation or reading from an actual home directory is involved.
fn capture_cells(name: &str, theme: Theme, b: &Buffer) {
    if name.is_empty() || std::env::var_os("SWEEP_CAPTURE_THEMES").is_none() {
        return;
    }
    let cells = b
        .content
        .iter()
        .map(|c| {
            (
                c.symbol(),
                c.fg.to_string(),
                c.bg.to_string(),
                c.modifier.contains(Modifier::BOLD),
                c.modifier.contains(Modifier::DIM),
                c.modifier.contains(Modifier::REVERSED),
            )
        })
        .collect::<Vec<_>>();
    println!(
        "FRAME {}",
        serde_json::to_string(&(name, format!("{theme:?}"), b.area.width, cells)).unwrap()
    );
}

fn frames(t: &mut Harness, name: &str) -> [Buffer; 4] {
    let mut reference = None;
    let original = t.app().theme;
    let frames = [Theme::Terminal, Theme::Mono, Theme::Midnight, Theme::Paper].map(|theme| {
        t.rt.app.theme = theme;
        let b = t.render_buffer().clone();
        inspect(theme, &b);
        capture_cells(name, theme, &b);
        let text = screen_text(&b);
        if let Some(expected) = &reference {
            if name == "help" && matches!(theme, Theme::Midnight | Theme::Paper) {
                let mut plain = b.clone();
                // Only the ten spare cells on the first five Help rows may change.
                for y in 2..7 {
                    for x in 67..77 {
                        plain[(x, y)].set_symbol(" ");
                    }
                }
                assert_eq!(&screen_text(&plain), expected);
                assert_ne!(&text, expected);
            } else {
                assert_eq!(&text, expected, "{name} {theme:?}");
            }
        } else {
            reference = Some(text);
        }
        b
    });
    t.rt.app.theme = original;
    frames
}

#[test]
fn explorer_and_confirmation() {
    let Case { mut t, calls, .. } = sample();
    let [terminal, mono, dark, light] = frames(&mut t, "explorer");
    for b in [&terminal, &mono] {
        assert!(b[(1, 0)].modifier.contains(Modifier::REVERSED));
        assert!(
            b[(32, 4)]
                .modifier
                .contains(Modifier::REVERSED | Modifier::DIM)
        );
        assert!(b[(1, 23)].modifier.contains(Modifier::DIM));
        assert!(b[(0, 3)].modifier.contains(Modifier::BOLD));
    }
    assert_eq!(terminal[(0, 3)].fg, Cyan);
    assert_eq!(terminal[(1, 5)].fg, Yellow);
    assert_eq!(terminal[(14, 3)].fg, Blue);
    for (b, canvas, fg, secondary, accent, band, focus, mark, warning) in [
        (
            &dark,
            Rgb(11, 9, 40),
            Rgb(243, 242, 252),
            Rgb(172, 175, 201),
            Rgb(135, 252, 178),
            Rgb(1, 88, 79),
            Rgb(245, 255, 249),
            Rgb(253, 212, 24),
            Rgb(255, 170, 8),
        ),
        (
            &light,
            Rgb(255, 249, 239),
            Rgb(20, 45, 48),
            Rgb(86, 97, 109),
            Rgb(0, 107, 86),
            Rgb(0, 61, 58),
            Rgb(219, 255, 225),
            Rgb(162, 78, 0),
            Rgb(132, 47, 10),
        ),
    ] {
        assert_eq!((b[(1, 0)].fg, b[(1, 0)].bg), (canvas, accent));
        assert_eq!(b[(12, 0)].fg, accent);
        assert_eq!(b[(8, 0)].fg, secondary);
        assert_eq!(b[(0, 3)].symbol(), "*");
        assert_eq!(b[(0, 3)].fg, mark);
        assert_eq!(b[(1, 5)].symbol(), "!");
        assert_eq!(b[(1, 5)].fg, warning);
        assert_eq!(b[(14, 3)].fg, accent);
        assert_eq!(b[(14, 4)].fg, Rgb(135, 252, 178));
        assert_eq!(b[(32, 4)].fg, focus);
        assert!((0..80).all(|x| b[(x, 4)].bg == band));
        assert_eq!(b[(79, 21)].bg, canvas);
        assert_eq!(b[(1, 22)].fg, mark);
        assert_eq!(b[(18, 22)].fg, fg);
        assert_eq!(b[(20, 23)].symbol(), "↑");
        assert_eq!(b[(20, 23)].fg, accent);
        assert_eq!(b[(23, 23)].fg, secondary);
        assert!(screen_text(b).contains("名前.txt") && screen_text(b).contains(r"tab\there"));
    }

    t.resize(40, 10);
    frames(&mut t, "narrow");
    t.resize(80, 24);
    t.chars("?");
    frames(&mut t, "help");
    t.key(KeyCode::Down);
    frames(&mut t, "");
    t.key(KeyCode::Esc);
    assert_eq!(frames(&mut t, "")[2], dark);
    prompt(&mut t);
    t.resize(80, 14);
    let [_, _, dark, light] = frames(&mut t, "confirm");
    for (b, danger) in [(&dark, Rgb(255, 151, 143)), (&light, Rgb(179, 27, 52))] {
        assert!(screen_text(b).contains("[ Cancel ]    Delete permanently"));
        assert_eq!(b[(1, 0)].fg, danger);
        assert_eq!(b[(15, 12)].fg, danger);
        assert_ne!(b[(2, 12)].bg, b[(15, 12)].bg);
    }
    t.key(KeyCode::Right);
    for b in &frames(&mut t, "delete")[2..] {
        assert!(screen_text(b).contains("[ Delete permanently ]"));
        assert_eq!(b[(15, 12)].fg, Rgb(255, 188, 190));
        assert_eq!(b[(14, 13)].symbol(), "E");
        assert_eq!(b[(14, 13)].fg, b[(1, 0)].fg);
        assert_ne!(b[(2, 12)].bg, b[(15, 12)].bg);
    }
    t.resize(40, 10);
    assert!(screen_text(&frames(&mut t, "")[2]).contains("[ Cancel ]"));
    t.key(KeyCode::Esc);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    t.resize(80, 24);
    t.chars("j k");
    assert!(t.settle());
    for b in &frames(&mut t, "focused")[2..] {
        assert!(screen_text(b).contains("*!"));
        assert_eq!(b[(0, 5)].fg, Rgb(253, 212, 24));
        assert_eq!(b[(1, 5)].fg, Rgb(255, 206, 137));
        assert_eq!(b[(14, 5)].fg, Rgb(135, 252, 178));
    }
    t.chars("W");
    assert!(t.pump_until(WAIT, |a| a.sweep.page == Page::Blocked));
    assert!(screen_text(&frames(&mut t, "")[3]).contains("Sweep blocked"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // A failing fake backend exercises the report without removing an entry.
    let Case { mut t, .. } = case(Behavior::Fail(0), false);
    prompt(&mut t);
    accept(&mut t);
    finished(&mut t);
    let [_, _, dark, light] = frames(&mut t, "");
    assert!(screen_text(&dark).contains("0 confirmed removed · 1 failed calls"));
    assert_eq!(dark[(1, 1)].fg, Rgb(255, 151, 143));
    assert_eq!(light[(1, 1)].fg, Rgb(179, 27, 52));
}

#[test]
fn report_controls_at_every_size() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.sweep.refreshing));
    gate.entered.recv_timeout(WAIT).unwrap();
    for ready in [false, true] {
        if ready {
            gate.release();
            finished(&mut t);
        }
        for (w, h) in [(40, 10), (80, 24), (120, 40)] {
            t.resize(w, h);
            let frames = frames(&mut t, "");
            let text = screen_text(&frames[1]);
            assert!(text.contains("Removal complete"));
            // A complete removal is never styled as an error.
            for (b, theme) in [(&frames[2], Theme::Midnight), (&frames[3], Theme::Paper)] {
                let cell = &b[(1, 1)];
                assert!(cell.modifier.contains(Modifier::BOLD), "{theme:?}");
                assert_ne!(Some(cell.fg), theme.error().fg, "{theme:?}");
            }
            if ready {
                assert!(text.contains("Measurements refreshed"));
                assert!(
                    text.contains("1 Overview · Enter/Esc back · q quit"),
                    "{text}"
                );
            } else {
                assert!(text.contains("Overview available after refresh"));
                assert!(
                    text.contains("x Stop refresh · q Quit · Ctrl+C twice"),
                    "{text}"
                );
                assert!(!text.contains("1 Overview"));
            }
        }
    }
}

#[test]
fn views_and_overlays() {
    let Case { mut t, .. } = sample();
    let before = frames(&mut t, "");
    for key in ["i", "f", "U"] {
        t.chars(key);
        let popup = frames(&mut t, "");
        for b in &popup[2..] {
            assert_eq!(b[(39, 12)].bg, b[(79, 21)].bg);
        }
        t.key(KeyCode::Esc);
        assert_eq!(frames(&mut t, ""), before);
    }
    t.chars("/ab|");
    frames(&mut t, "");
    t.key(KeyCode::Esc);
    for (w, h) in [(40, 10), (80, 24), (120, 40), (39, 9), (120, 40)] {
        t.resize(w, h);
        for n in '1'..='7' {
            t.key(KeyCode::Char(n));
            assert!(t.settle());
            let b = frames(&mut t, "");
            if w < 40 {
                assert!(screen_text(&b[2]).contains("too small"));
            } else if n == '7' {
                assert!(screen_text(&b[2]).contains("READ-ONLY"));
            }
        }
    }
    t.chars(" ");
    assert!(t.settle());
    for b in &frames(&mut t, "")[2..] {
        assert_eq!(b[(0, 3)].symbol(), "*");
        assert_eq!(b[(0, 3)].fg, Rgb(253, 212, 24));
        assert_eq!(b[(119, 3)].bg, b[(0, 3)].bg);
    }
    t.chars("i");
    frames(&mut t, "");
    t.resize(40, 10);
    frames(&mut t, "");
}

#[test]
fn scan_motif_obeys_lifecycle() {
    let fs = Arc::new(MemFs::new());
    fs.file("/r/cache/data", 1, 1);
    let mut gate = fs.gate("/r/cache");
    let mut t = Harness::new(Engine::new(fs, 1), config(), env(), 80, 24);
    gate.entered.recv_timeout(WAIT).unwrap();
    let start = t.app().scan_started;
    for theme in [Theme::Midnight, Theme::Paper] {
        let a = &mut t.rt.app;
        a.theme = theme;
        a.phase = Phase::Scanning(crate::scanner::Phase::Traversing);
        a.progress = Some(crate::scanner::Progress::default());
        a.update(Msg::Tick, start);
        let first = t.render_buffer().clone();
        inspect(theme, &first);
        t.rt.app
            .update(Msg::Tick, start + Duration::from_millis(500));
        assert_ne!(first[(71, 5)].symbol(), t.render_buffer()[(71, 5)].symbol());
        t.resize(40, 10);
        assert!(!t.render().contains('▀'));
        t.resize(80, 24);
        t.rt.app
            .progress
            .as_mut()
            .unwrap()
            .stalled
            .push(crate::scanner::Stall {
                path: "/r/cache".into(),
                waiting: Duration::from_secs(10),
            });
        assert!(!t.render().contains('▀'));
        t.rt.app.phase = Phase::Cancelling;
        t.rt.app.progress = None;
        assert!(!t.render().contains('▀'));
        t.rt.app.phase = Phase::Failed("synthetic failure".into());
        let failed = t.render_buffer();
        inspect(theme, failed);
        assert!(!screen_text(failed).contains('▀'));
        assert_eq!(failed[(3, 3)].fg, theme.error().fg.unwrap());
    }
    gate.release();
}
