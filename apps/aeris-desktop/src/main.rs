//! Aeris desktop prototype: shows a LOCAL HTML file in a native X11 window (ADR 0004).
//! Offline only: there is no network code, no address bar and no JavaScript.
//!
//! aeris-desktop <file.html>          interactive (scroll: wheel, arrows, PgUp/PgDn, Home/End; quit: Esc/q)
//! aeris-desktop --smoke <file.html>  open, present, read pixels back from the server and compare
use aeris_platform::x11::Window;
use aeris_platform::{Event, Key};
use std::process::ExitCode;

struct Page {
    doc: aeris_dom::Document,
    fonts: aeris_text::SystemFonts,
    rgba: Vec<u8>,
    w: u32,
    h: u32,
}

impl Page {
    fn render(&mut self, width: u32, viewport_h: u32) -> Result<(), String> {
        let ctx = aeris_style::Context {
            viewport_w: width as f32,
            viewport_h: viewport_h as f32,
        };
        let styles = aeris_style::compute(&self.doc, ctx);
        let lay = aeris_layout::layout(&self.doc, &styles, &self.fonts, ctx);
        for u in styles.unsupported.iter().chain(lay.unsupported.iter()) {
            eprintln!("unsupported: {u}");
        }
        let dl = aeris_layout::display_list(&lay);
        let r = aeris_raster::rasterize(&dl, &self.fonts, None).map_err(|e| format!("{e:?}"))?;
        if r.clipped {
            eprintln!("warning: page clipped to {} px", r.pixmap.height());
        }
        self.w = r.pixmap.width();
        self.h = r.pixmap.height();
        self.rgba = r
            .pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), 255]
            })
            .collect();
        Ok(())
    }

    /// Window-sized slice starting at `scroll`, padded with the last row's background if short.
    fn viewport(&self, ww: u32, wh: u32, scroll: u32) -> Vec<u8> {
        let mut out = vec![255u8; (ww * wh * 4) as usize];
        let cw = ww.min(self.w) as usize;
        for y in 0..wh as usize {
            let sy = scroll as usize + y;
            if sy >= self.h as usize {
                break;
            }
            let src = &self.rgba[sy * self.w as usize * 4..][..cw * 4];
            out[y * ww as usize * 4..][..cw * 4].copy_from_slice(src);
        }
        out
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (smoke, file) = match args.as_slice() {
        [f] => (false, f.clone()),
        [s, f] if s == "--smoke" => (true, f.clone()),
        _ => {
            eprintln!("usage: aeris-desktop [--smoke] <local-file.html>");
            return ExitCode::from(2);
        }
    };
    let src = match std::fs::metadata(&file).and_then(|m| {
        if m.len() > 16 << 20 {
            Err(std::io::Error::other("too large"))
        } else {
            std::fs::read(&file)
        }
    }) {
        Ok(b) => match String::from_utf8(b) {
            Ok(s) => s,
            Err(_) => {
                eprintln!("unsupported: non-UTF-8 input");
                return ExitCode::from(3);
            }
        },
        Err(e) => {
            eprintln!("error: cannot read file: {e}");
            return ExitCode::from(1);
        }
    };
    let doc = match aeris_dom::parse(&src, aeris_html::Limits::default()) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {e:?}");
            return ExitCode::from(3);
        }
    };
    let fonts = match aeris_text::SystemFonts::load() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e:?}");
            return ExitCode::from(4);
        }
    };
    let (mut ww, mut wh) = (800u32, 600u32);
    let mut page = Page {
        doc,
        fonts,
        rgba: vec![],
        w: 0,
        h: 0,
    };
    if let Err(e) = page.render(ww, wh) {
        eprintln!("error: {e}");
        return ExitCode::from(3);
    }
    let name = std::path::Path::new(&file)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut win = match Window::open(&format!("Aeris (offline prototype) - {name}"), ww, wh) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("error: cannot open window: {e:?}");
            return ExitCode::from(5);
        }
    };
    let mut scroll: u32 = 0;
    let step = 40;
    loop {
        let ev = match win.next_event() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("error: {e:?}");
                return ExitCode::from(5);
            }
        };
        let max_scroll = page.h.saturating_sub(wh);
        let mut redraw = false;
        match ev {
            Event::Close | Event::Key(Key::Escape) | Event::Key(Key::Q) => {
                return ExitCode::SUCCESS
            }
            Event::Expose => redraw = true,
            Event::Resized { width, height } => {
                (ww, wh) = (width.max(1), height.max(1));
                if let Err(e) = page.render(ww, wh) {
                    eprintln!("error: {e}");
                    return ExitCode::from(3);
                }
                scroll = scroll.min(page.h.saturating_sub(wh));
                redraw = true;
            }
            Event::Scroll { down: true } | Event::Key(Key::Down) => {
                scroll = (scroll + step).min(max_scroll);
                redraw = true;
            }
            Event::Scroll { down: false } | Event::Key(Key::Up) => {
                scroll = scroll.saturating_sub(step);
                redraw = true;
            }
            Event::Key(Key::PageDown) | Event::Key(Key::Space) => {
                scroll = (scroll + wh * 9 / 10).min(max_scroll);
                redraw = true;
            }
            Event::Key(Key::PageUp) => {
                scroll = scroll.saturating_sub(wh * 9 / 10);
                redraw = true;
            }
            Event::Key(Key::Home) => {
                scroll = 0;
                redraw = true;
            }
            Event::Key(Key::End) => {
                scroll = max_scroll;
                redraw = true;
            }
            Event::Key(_) => {}
        }
        if redraw {
            let img = page.viewport(ww, wh, scroll);
            if let Err(e) = win.present(&img, ww, wh) {
                eprintln!("error: {e:?}");
                return ExitCode::from(5);
            }
            if smoke {
                return smoke_check(&mut win, &img, ww, wh);
            }
        }
    }
}

fn smoke_check(win: &mut Window, img: &[u8], w: u32, h: u32) -> ExitCode {
    if let Err(e) = win.sync() {
        eprintln!("smoke: sync failed: {e:?}");
        return ExitCode::from(6);
    }
    let px = match win.read_pixels(0, 0, w as u16, h as u16) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("smoke: GetImage failed: {e:?}");
            return ExitCode::from(6);
        }
    };
    let total = (w * h) as usize;
    let same = px
        .iter()
        .zip(img.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a[0] == b[0] && a[1] == b[1] && a[2] == b[2])
        .count();
    let non_bg = img
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] != img[..3])
        .count();
    println!("smoke: window {w}x{h}, pixels read {}, matching {same}/{total}, non-background pixels in frame {non_bg}", px.len());
    if px.len() == total && same == total && non_bg > 0 {
        println!("smoke: PASS");
        ExitCode::SUCCESS
    } else {
        println!("smoke: FAIL");
        ExitCode::from(6)
    }
}
