//! Aeris desktop prototype (browser process). Shows a LOCAL HTML file in a native X11 window.
//! Page content is parsed, styled and laid out in a separate sandboxed renderer process
//! (`--type=renderer`, ADR 0005/0006); this process rasterizes the validated display list.
//! Offline only: there is no network code, no address bar and no JavaScript execution in pages.
//!
//! aeris-desktop <file.html>          interactive (scroll: wheel, arrows, PgUp/PgDn, Home/End;
//!                                    R: reload; Esc/q: quit)
//! aeris-desktop --smoke <file.html>  open, present, read pixels back from the server and compare
use aeris_content::{HostError, RendererHost};
use aeris_ipc::DocId;
use aeris_platform::x11::Window;
use aeris_platform::{Event, Key};
use std::process::ExitCode;

struct Page {
    src: String,
    fonts: aeris_text::SystemFonts,
    host: Option<RendererHost>,
    epoch: u32,
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    status: String,
}

fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '&' => "&amp;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Browser-internal page: fixed markup, rendered in this process from trusted constants only.
fn internal_page(title: &str, detail: &str) -> String {
    format!(
        "<body style='font-family:sans-serif;background:#F7F8FA;color:#17212B;margin:48px'>\
         <h1 style='color:#176C65'>{}</h1><p>{}</p><p style='color:#555'>Press R to reload, Esc to quit.</p></body>",
        escape(title),
        escape(detail)
    )
}

impl Page {
    fn raster(&mut self, list: &aeris_layout::DisplayList) -> Result<(), String> {
        let r = aeris_raster::rasterize(list, &self.fonts, None).map_err(|e| format!("{e:?}"))?;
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

    fn render_internal(&mut self, html: &str, width: u32, height: u32) -> Result<(), String> {
        let doc =
            aeris_dom::parse(html, aeris_html::Limits::default()).map_err(|e| format!("{e:?}"))?;
        let ctx = aeris_style::Context {
            viewport_w: width as f32,
            viewport_h: height as f32,
            scripting: false,
        };
        let styles = aeris_style::compute(&doc, ctx);
        let lay = aeris_layout::layout(&doc, &styles, &self.fonts, ctx);
        let dl = aeris_layout::display_list(&lay);
        self.raster(&dl)
    }

    fn render(&mut self, width: u32, height: u32) -> Result<(), String> {
        if self.host.as_ref().is_none_or(|h| !h.is_alive()) {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            match RendererHost::spawn(
                &exe,
                &["--type=renderer"],
                aeris_text::FontSource::catalog(&self.fonts.source),
            ) {
                Ok(h) => {
                    self.status = format!(
                        "renderer pid={} seccomp=true namespaces={}",
                        h.pid, h.namespaces
                    );
                    self.host = Some(h);
                }
                Err(HostError::SandboxUnavailable) => {
                    self.status = "sandbox unavailable".into();
                    let page = internal_page("Sandbox unavailable", "Aeris will not display web content without its process sandbox on this system.");
                    return self.render_internal(&page, width, height);
                }
                Err(e) => return Err(format!("cannot start renderer: {e:?}")),
            }
        }
        self.epoch += 1;
        let host = self.host.as_mut().unwrap();
        match host.render(
            &self.fonts.source,
            DocId(1),
            self.epoch,
            &self.src,
            width,
            height,
        ) {
            Ok(frame) => {
                for u in &frame.unsupported {
                    eprintln!("unsupported: {u}");
                }
                // Console output is page content: printed only when the user opts in.
                if std::env::var_os("AERIS_DEVTOOLS_CONSOLE").is_some() {
                    for c in &frame.console {
                        eprintln!("[console] {c}");
                    }
                }
                self.raster(&frame.list)
            }
            Err(HostError::Load(m)) => {
                let page = internal_page("This page uses unsupported features", &m);
                self.render_internal(&page, width, height)
            }
            Err(e) => {
                eprintln!("renderer failure: {e:?}");
                self.status = format!("renderer failure: {e:?}");
                let page = internal_page(
                    "This page crashed",
                    "The renderer process stopped. Other windows are not affected.",
                );
                self.render_internal(&page, width, height)
            }
        }
    }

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
    if args.first().map(String::as_str) == Some("--type=renderer") {
        aeris_content::renderer_main();
    }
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
    let fonts = match aeris_text::SystemFonts::load() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e:?}");
            return ExitCode::from(4);
        }
    };
    let (mut ww, mut wh) = (800u32, 600u32);
    let mut page = Page {
        src,
        fonts,
        host: None,
        epoch: 0,
        rgba: vec![],
        w: 0,
        h: 0,
        status: String::new(),
    };
    if let Err(e) = page.render(ww, wh) {
        eprintln!("error: {e}");
        return ExitCode::from(3);
    }
    eprintln!("{}", page.status);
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
        let mut rerender = false;
        match ev {
            Event::Close | Event::Key(Key::Escape) | Event::Key(Key::Q) => {
                return ExitCode::SUCCESS
            }
            Event::Expose => redraw = true,
            Event::Resized { width, height } => {
                (ww, wh) = (width.max(1), height.max(1));
                rerender = true;
            }
            Event::Key(Key::R) => rerender = true,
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
        if rerender {
            if let Err(e) = page.render(ww, wh) {
                eprintln!("error: {e}");
                return ExitCode::from(3);
            }
            scroll = scroll.min(page.h.saturating_sub(wh));
            redraw = true;
        }
        if redraw {
            let img = page.viewport(ww, wh, scroll);
            if let Err(e) = win.present(&img, ww, wh) {
                eprintln!("error: {e:?}");
                return ExitCode::from(5);
            }
            if smoke {
                println!("smoke: {}", page.status);
                return smoke_check(&mut win, &img, ww, wh, &page.status);
            }
        }
    }
}

fn smoke_check(win: &mut Window, img: &[u8], w: u32, h: u32, status: &str) -> ExitCode {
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
    if px.len() == total && same == total && non_bg > 0 && status.contains("seccomp=true") {
        println!("smoke: PASS");
        ExitCode::SUCCESS
    } else {
        println!("smoke: FAIL");
        ExitCode::from(6)
    }
}
