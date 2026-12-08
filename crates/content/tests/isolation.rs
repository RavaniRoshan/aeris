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
    match h.render(&fonts, DocId(4), 7, "<table><tr><td>x</table>", 100, 100) {
        Err(HostError::Load(m)) => assert!(m.contains("Unsupported"), "{m}"),
        other => panic!("{other:?}"),
    }
    // The renderer survives a load error and keeps serving.
    assert!(h.render(&fonts, DocId(4), 8, "<p>ok</p>", 100, 100).is_ok());
}
