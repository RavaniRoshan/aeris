//! Multi-process tests: a real sandboxed renderer process renders, is denied file access, and a
//! crash in one renderer leaves another working.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use aeris_content::{HostError, RendererHost};
use aeris_ipc::DocId;
use aeris_layout::Item;
use aeris_text::{FontSource, LocalFonts};
use std::path::Path;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_aeris-renderer"))
}

#[test]
fn sandboxed_renderer_renders_with_brokered_fonts() {
    let fonts = LocalFonts::load().expect("system fonts");
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).expect("spawn renderer");
    assert_ne!(h.pid, std::process::id());
    let f = h
        .render(
            &fonts,
            DocId(1),
            1,
            "<body style='background:#eee'><h1>Hello</h1><p>isolated <b>renderer</b></p>",
            640,
            480,
        )
        .expect("frame");
    let glyphs: usize = f
        .list
        .items
        .iter()
        .map(|i| {
            if let Item::Glyphs { glyphs, .. } = i {
                glyphs.len()
            } else {
                0
            }
        })
        .sum();
    assert!(glyphs >= 20, "glyphs {glyphs}");
    assert_eq!(f.list.background, aeris_layout::Rgba(0xee, 0xee, 0xee, 255));
    // The renderer cannot read files even though it runs as the same user.
    assert!(!h.probe().unwrap(), "renderer could read /etc/passwd");
    assert!(
        std::fs::read("/etc/passwd").is_ok(),
        "control: the test process itself can read it"
    );
}

#[test]
fn crash_is_contained_to_one_renderer() {
    let fonts = LocalFonts::load().unwrap();
    let mut a = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let mut b = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    a.crash_for_testing().unwrap();
    match a.render(&fonts, DocId(2), 1, "<p>x</p>", 100, 100) {
        // A Rust panic exits with status 101; a seccomp kill would report a signal instead.
        Err(HostError::Crashed(status)) => assert!(status.contains("101"), "{status}"),
        other => panic!("expected crash, got {other:?}"),
    }
    assert!(!a.is_alive());
    let f = b
        .render(&fonts, DocId(3), 1, "<p>still alive</p>", 300, 100)
        .expect("other renderer unaffected");
    assert!(!f.list.items.is_empty());
}

#[test]
fn unsupported_content_reports_load_error() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let deep = "<div>".repeat(600);
    match h.render(&fonts, DocId(4), 7, &deep, 100, 100) {
        Err(HostError::Load(m)) => assert!(m.contains("LimitExceeded"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Grid containers lay out as blocks and are reported as unsupported.
    let f = h
        .render(
            &fonts,
            DocId(4),
            9,
            "<div style='display:grid'>x</div>",
            100,
            100,
        )
        .unwrap();
    assert!(
        f.unsupported.iter().any(|u| u.contains("grid layout")),
        "{:?}",
        f.unsupported
    );
    // The renderer survives a load error and keeps serving.
    assert!(h.render(&fonts, DocId(4), 8, "<p>ok</p>", 100, 100).is_ok());
}

#[test]
fn scripts_run_inside_the_sandboxed_renderer() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body><p id=p>static</p><script>
        document.body.style.backgroundColor = 'rgb(10, 20, 30)';
        document.getElementById('p').textContent = 'changed by script';
        console.log('hello from page', 1 + 1);
        let fsOk = typeof require === 'undefined' && typeof fetch === 'undefined';
        console.log('no fs/network APIs:', fsOk);
        null.boom;
    </script><noscript>hidden when scripting</noscript>";
    let f = h
        .render(&fonts, DocId(5), 1, html, 400, 300)
        .expect("frame");
    assert_eq!(f.list.background, aeris_layout::Rgba(10, 20, 30, 255));
    assert_eq!(f.console[0], "hello from page 2");
    assert_eq!(f.console[1], "no fs/network APIs: true");
    assert!(
        f.console[2].starts_with("Uncaught TypeError: Cannot read properties of null"),
        "{:?}",
        f.console
    );
    // "changed by script" is 17 characters; the static text was 6 and noscript is not rendered.
    let glyphs: usize = f
        .list
        .items
        .iter()
        .map(|i| {
            if let Item::Glyphs { glyphs, .. } = i {
                glyphs.len()
            } else {
                0
            }
        })
        .sum();
    assert_eq!(glyphs, 17, "{glyphs}");
}

#[test]
fn runaway_script_does_not_hang_the_browser() {
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let t = std::time::Instant::now();
    let f = h
        .render(
            &fonts,
            DocId(6),
            1,
            "<script>for (;;) {}</script><p>x</p>",
            200,
            100,
        )
        .expect("frame after budget");
    assert!(
        f.console
            .iter()
            .any(|c| c.contains("execution budget exhausted")),
        "{:?}",
        f.console
    );
    assert!(t.elapsed().as_secs() < 20, "took {:?}", t.elapsed());
}

#[test]
fn input_events_reach_page_scripts_in_the_renderer() {
    use aeris_ipc::InputEvent;
    let fonts = LocalFonts::load().unwrap();
    let mut h = RendererHost::spawn(exe(), &[], fonts.catalog()).unwrap();
    let html = "<body style='margin:0'><div id=box style='width:100px;height:50px;background:rgb(0,0,255)'></div>\
        <script>var b = document.getElementById('box');\
        console.log(b.getBoundingClientRect().width, b.offsetHeight, getComputedStyle(b).width, document.elementFromPoint(10, 10) === b);\
        b.addEventListener('mousedown', e => console.log('down', e.clientX, e.clientY));\
        b.addEventListener('click', e => { console.log('click', e.target.id); b.style.background = 'rgb(255,0,0)'; });\
        document.body.addEventListener('keydown', e => console.log('key', e.key));</script>";
    let f = h.render(&fonts, DocId(5), 1, html, 400, 300).unwrap();
    assert_eq!(f.console, vec!["100 50 100px true"]);
    let blue = |f: &aeris_content::Frame, c: (u8, u8, u8)| {
        f.list.items.iter().any(|i| {
            matches!(i, Item::Rect { color, w, .. } if (color.0, color.1, color.2) == c && *w == 100.0)
        })
    };
    assert!(blue(&f, (0, 0, 255)));
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseDown {
                x: 20.0,
                y: 10.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["down 20 10"]);
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseUp {
                x: 25.0,
                y: 12.0,
                button: 0,
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["click box"]);
    assert!(blue(&f, (255, 0, 0)), "click handler restyled the box");
    // Mouse up outside the element after a down inside: no click.
    h.input(
        &fonts,
        DocId(5),
        1,
        400,
        InputEvent::MouseDown {
            x: 20.0,
            y: 10.0,
            button: 0,
        },
    )
    .unwrap();
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::MouseUp {
                x: 300.0,
                y: 200.0,
                button: 0,
            },
        )
        .unwrap();
    assert!(f.console.is_empty(), "{:?}", f.console);
    let f = h
        .input(
            &fonts,
            DocId(5),
            1,
            400,
            InputEvent::Key {
                down: true,
                key: "a".into(),
                code: "KeyA".into(),
            },
        )
        .unwrap();
    assert_eq!(f.console, vec!["key a"]);
    // Stale epoch: rejected with a load error, renderer keeps serving.
    match h.input(
        &fonts,
        DocId(5),
        2,
        400,
        InputEvent::MouseDown {
            x: 1.0,
            y: 1.0,
            button: 0,
        },
    ) {
        Err(HostError::Load(m)) => assert!(m.contains("stale"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(h.render(&fonts, DocId(6), 1, "<p>ok</p>", 100, 100).is_ok());
}
