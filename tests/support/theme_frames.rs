//! One synthetic scan, rendered through the production views for every theme.
//! Use the private fake manual worker so even confirmation is fixture-only.
use super::*;
use crate::tui::{Theme, screen_text};
#[path = "capture.rs"]
mod capture;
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

// Locate the first cell of a label on its required row. The layout can
// compact earlier groups or change their order without losing style coverage.
fn label<'a>(b: &'a Buffer, y: u16, needle: &str) -> &'a ratatui::buffer::Cell {
    let text = screen_text(b);
    let row = text.lines().nth(y as usize).unwrap();
    let (before, _) = row
        .split_once(needle)
        .unwrap_or_else(|| panic!("{needle:?} missing from row {y}: {row}"));
    &b[(crate::tui::text::width(before) as u16, y)]
}

pub(super) fn inspect(theme: Theme, b: &Buffer) {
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

// Independent 10×5 expectations include the negative space between tufts.
fn check_broom(b: &Buffer, theme: Theme, (x, top): (u16, u16), flex: bool) {
    let [tufts, tips] = if flex {
        [" ▄█▀███   ", "   ▀▀▄█   "]
    } else {
        ["▄▄▀████   ", "  ▀▀▄█▀   "]
    };
    let rows = ["        ▄█", "      ▄█▀ ", "   ▄▄██▄  ", tufts, tips];
    let blank = &b[(x - 1, top)];
    assert_eq!(blank.symbol(), " ");
    for (y, row) in (top..top + 5).zip(rows) {
        assert_eq!(row.chars().count(), 10);
        for (i, ch) in (0..10).zip(row.chars()) {
            let mut expected = blank.clone();
            if ch != ' ' {
                let style = if y == top + 2 && i >= 5 {
                    theme.bar()
                } else {
                    theme.mark()
                };
                expected.set_char(ch).set_style(style);
            }
            assert_eq!(b[(x + i, y)], expected, "{theme:?} column {i}, row {y}");
        }
    }
}

// These frames have only single-column glyphs. Check what a redraw leaves
// on the backend as well as what the renderer composed.
fn redraw(t: &mut Harness) -> Buffer {
    let b = t.render_buffer().clone();
    assert_eq!(t.terminal.backend().buffer(), &b);
    b
}

fn no_broom(t: &mut Harness) {
    let b = redraw(t);
    assert!(!screen_text(&b).contains(['▀', '▄', '█']));
}

pub(super) fn frames(t: &mut Harness, name: &str) -> [Buffer; 4] {
    let mut reference = None;
    let original = t.app().theme;
    let frames = [Theme::Terminal, Theme::Mono, Theme::Midnight, Theme::Paper].map(|theme| {
        t.rt.app.theme = theme;
        let b = t.render_buffer().clone();
        inspect(theme, &b);
        capture::cells(name, theme, &b);
        let text = screen_text(&b);
        if let Some(expected) = &reference {
            if matches!(name, "help" | "scan-rest" | "scan-flex")
                && matches!(theme, Theme::Midnight | Theme::Paper)
            {
                // Help uses the full height, so its first inner row is 1.
                let (left, top) = if name == "help" { (67, 1) } else { (68, 2) };
                check_broom(&b, theme, (left, top), name == "scan-flex");
                let mut plain = b.clone();
                // Only the ten spare cells on the first five rows may change.
                for y in top..top + 5 {
                    for x in left..left + 10 {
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
fn volume_capacity() {
    use crate::platform::Volume;
    use crate::tui::driver::DriverEvent;

    let fs = Arc::new(MemFs::new());
    let mut cfg = config();
    let mut paths = Vec::new();
    for (path, mb) in [
        ("/Projects", 12_500),
        ("/Builds", 8_000),
        ("/Archives", 3_200),
        ("/Packages", 1_100),
        ("/Logs", 200),
    ] {
        fs.file(&format!("{path}/data"), mb * 1_000_000, mb * 1_000_000);
        paths.push(path.into());
    }
    cfg.request.scope = Scope::Paths(paths);
    let mut t = Harness::new(Engine::new(fs, 1), cfg, env(), 100, 16);
    assert!(t.settle());
    let mut data = Volume {
        mount_point: "/System/Volumes/Data".into(),
        fs_type: "apfs".into(),
        local: true,
        total: 994_662_584_320,
        used: 735_806_894_080,
        available: 258_855_690_240,
        important: Some(332_514_689_342),
        ..Volume::default()
    };
    let publish = |t: &mut Harness, volume| {
        t.send(Msg::Driver(DriverEvent::Volumes {
            generation: t.app().generation,
            volumes: vec![volume],
        }));
    };
    publish(&mut t, data.clone());
    for (width, height, name) in [(100, 16, "capacity"), (40, 10, "capacity-narrow")] {
        t.resize(width, height);
        for b in frames(&mut t, name) {
            assert!(label(&b, 4, "Free now").modifier.contains(Modifier::BOLD));
            assert!(screen_text(&b).contains("Estimated for important writes 332.5 GB"));
        }
    }
    data.available = 265_200_000_000;
    data.used = 729_462_584_320;
    data.important = None;
    publish(&mut t, data);
    for b in frames(&mut t, "capacity-fallback") {
        assert!(screen_text(&b).contains("Free now 265.2 GB"));
        assert!(!screen_text(&b).contains("important writes"));
    }
    t.chars("?");
    for b in frames(&mut t, "capacity-help") {
        assert!(screen_text(&b).contains("purgeable"));
    }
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
        assert!(label(b, 23, "↑↓").modifier.contains(Modifier::BOLD));
        assert!(label(b, 23, "move").modifier.contains(Modifier::DIM));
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
        assert_eq!(label(b, 23, "↑↓").fg, accent);
        assert_eq!(label(b, 23, "move").fg, secondary);
        assert!(screen_text(b).contains("名前.txt") && screen_text(b).contains(r"tab\there"));
    }

    t.resize(40, 10);
    frames(&mut t, "narrow");
    t.resize(80, 24);
    t.chars("?");
    let help = frames(&mut t, "help");
    let clock = t.app().clock;
    t.rt.app.update(Msg::Tick, clock + 2 * crate::tui::TICK);
    t.rt.app.theme = Theme::Paper;
    assert_eq!(redraw(&mut t), help[3]);
    t.key(KeyCode::Down);
    no_broom(&mut t);
    frames(&mut t, "");
    t.key(KeyCode::Home);
    assert_eq!(redraw(&mut t), help[3]);
    t.resize(65, 24);
    no_broom(&mut t);
    t.resize(80, 24);
    assert_eq!(redraw(&mut t), help[3]);
    t.key(KeyCode::Esc);
    assert_eq!(frames(&mut t, "")[2], dark);
    prompt(&mut t);
    t.resize(80, 14);
    let [terminal, mono, dark, light] = frames(&mut t, "confirm");
    for b in [&terminal, &mono] {
        assert!(label(b, 12, "Cancel").modifier.contains(Modifier::REVERSED));
        assert!(!label(b, 12, "Delete").modifier.contains(Modifier::REVERSED));
    }
    for (b, danger) in [(&dark, Rgb(255, 151, 143)), (&light, Rgb(179, 27, 52))] {
        assert!(screen_text(b).contains("[ Cancel ]    Delete"));
        assert_eq!(b[(1, 0)].fg, danger);
        assert_eq!(label(b, 12, "Delete").fg, danger);
        assert_ne!(label(b, 13, "Enter").fg, danger);
        assert_ne!(label(b, 12, "Cancel").bg, label(b, 12, "Delete").bg);
    }
    t.key(KeyCode::Right);
    let armed = frames(&mut t, "delete");
    for b in &armed[..2] {
        assert!(!label(b, 12, "Cancel").modifier.contains(Modifier::REVERSED));
        assert!(label(b, 12, "Delete").modifier.contains(Modifier::REVERSED));
    }
    for b in &armed[2..] {
        assert!(screen_text(b).contains("[ Delete ]"));
        assert_eq!(label(b, 12, "Delete").fg, Rgb(255, 188, 190));
        assert_eq!(label(b, 13, "Enter").fg, b[(1, 0)].fg);
        assert_ne!(label(b, 12, "Cancel").bg, label(b, 12, "Delete").bg);
    }
    t.resize(40, 10);
    assert!(screen_text(&frames(&mut t, "")[2]).contains("[ Cancel ]    Delete"));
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
    assert!(screen_text(&dark).contains("0 confirmed removed · 1 failed call"));
    assert_eq!(dark[(1, 1)].fg, Rgb(255, 151, 143));
    assert_eq!(light[(1, 1)].fg, Rgb(179, 27, 52));
}

#[test]
fn report_controls_at_every_size() {
    let Case { mut t, fs, .. } = case(Behavior::Remove, false);
    let mut gate = fs.gate_resolve("/r");
    prompt(&mut t);
    accept(&mut t);
    assert!(t.pump_until(WAIT, |a| a.refreshing()));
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
            // Narrow terminals shorten labels but keep every group.
            let keys = text.lines().last().unwrap();
            if ready {
                assert!(text.contains("Measurements refreshed"));
                assert!(text.contains("Enter opens Overview · Space to mark"));
                for key in ["↑↓ scroll", "1 Overview", "Esc back", "q quit"] {
                    assert!(keys.contains(key), "{key}\n{text}");
                }
            } else {
                assert!(text.contains("Enter Overview · Esc back"));
                assert!(text.contains("Ctrl+C stop"), "{text}");
                let stop = if w == 40 { "x stop" } else { "x/Ctrl+C stop" };
                for key in ["↑↓ scroll", "1 Overview", stop, "q quit"] {
                    assert!(keys.contains(key), "{key}\n{text}");
                }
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
    use crate::scanner::{Phase as Scan, Progress, Stall};
    use crate::tui::TICK;

    let fs = Arc::new(MemFs::new());
    fs.file("/r/cache/data", 1, 1);
    let mut gate = fs.gate("/r/cache");
    let mut t = Harness::new(Engine::new(fs, 1), config(), env(), 80, 24);
    gate.entered.recv_timeout(WAIT).unwrap();
    let start = t.app().scan_started;
    t.rt.app.phase = Phase::Scanning(Scan::Traversing);
    t.rt.app.progress = Some(Progress::default());
    t.rt.app.update(Msg::Tick, start);
    let rest = frames(&mut t, "scan-rest");
    t.rt.app.update(Msg::Tick, start + 2 * TICK);
    let flex = frames(&mut t, "scan-flex");
    for theme in [Theme::Terminal, Theme::Mono] {
        t.rt.app.theme = theme;
        for tick in [0, 2] {
            t.rt.app.update(Msg::Tick, start + tick * TICK);
            no_broom(&mut t);
        }
    }
    for (i, theme) in [(2, Theme::Midnight), (3, Theme::Paper)] {
        t.rt.app.theme = theme;
        t.rt.app.phase = Phase::Scanning(Scan::Traversing);
        t.rt.app.progress = Some(Progress::default());
        for tick in 0..=4 {
            t.rt.app.update(Msg::Tick, start + tick * TICK);
            check_broom(&redraw(&mut t), theme, (68, 2), matches!(tick, 2 | 3));
        }
        // Same elapsed label at 0 and 500 ms. Only straw tips may move.
        assert_ne!(flex[i], rest[i]);
        let mut fixed = flex[i].clone();
        for y in 5..7 {
            for x in 68..78 {
                fixed[(x, y)] = rest[i][(x, y)].clone();
            }
        }
        assert_eq!(fixed, rest[i]);

        t.resize(63, 24);
        no_broom(&mut t);
        t.resize(80, 24);
        t.rt.app.update(Msg::Tick, start + 2 * TICK);
        assert_eq!(redraw(&mut t), flex[i]);
        // Long paths fill their own rows below the broom. A slow directory
        // read pauses the sweep without removing the mark.
        let p = t.rt.app.progress.as_mut().unwrap();
        p.current = Some(format!("/r/{}/tail", "deep/".repeat(60)).into());
        p.stalled = (0..3)
            .map(|n| Stall {
                path: format!("/r/slow-{n}/{}", "long/".repeat(60)).into(),
                waiting: Duration::from_secs(10),
            })
            .collect();

        for width in [80, 288] {
            t.resize(width, 24);
            t.rt.app.update(Msg::Tick, start + 2 * TICK);

            let waiting = redraw(&mut t);
            let text = screen_text(&waiting);

            assert!(text.contains("/tail"));
            assert_eq!(text.matches("Waiting 10s on /r/slow-").count(), 3);
            check_broom(&waiting, theme, (width - 12, 2), false);
        }

        t.resize(80, 24);
        t.rt.app.progress.as_mut().unwrap().stalled.clear();
        t.rt.app.update(Msg::Tick, start + 2 * TICK);
        check_broom(&redraw(&mut t), theme, (68, 2), true);

        // Without counters only the phase and elapsed rows remain, so the
        // drawing keeps clear space.
        t.rt.app.progress = None;
        check_broom(&redraw(&mut t), theme, (68, 2), true);
        t.rt.app.progress = Some(Progress::default());
        for phase in [
            Phase::Discovering,
            Phase::Scanning(Scan::Finalizing),
            Phase::Scanning(Scan::Complete),
            Phase::Cancelling,
            Phase::Failed("synthetic failure".into()),
        ] {
            t.rt.app.phase = Phase::Scanning(Scan::Resolving);
            check_broom(&redraw(&mut t), theme, (68, 2), true);
            t.rt.app.phase = phase;
            no_broom(&mut t);
        }
        let failed = t.render_buffer();
        inspect(theme, failed);
        assert_eq!(failed[(3, 3)].fg, theme.error().fg.unwrap());
    }
    gate.release();
}
