//! Aeris desktop prototype (browser process). Shows a LOCAL HTML file in a native X11 window.
//! Page content is parsed, styled and laid out in a separate sandboxed renderer process
//! (`--type=renderer`, ADR 0005/0006); this process rasterizes the validated display list.
//! Offline only: there is no network code and no address bar. Page scripts run in the renderer;
//! mouse buttons and keys are forwarded to the page as DOM events.
//!
//! aeris-desktop <file.html>          interactive (scroll: wheel, arrows, PgUp/PgDn, Home/End;
//!                                    F5: reload; Esc: quit; other keys and clicks go to the page)
//! aeris-desktop --smoke <file.html>  open, present, read pixels back from the server and compare
//! aeris-desktop --smoke-click <file.html> <x> <y>
//!                                    present, deliver a click at (x, y) through the X server and
//!                                    check that the page re-rendered differently
use aeris_content::{HostError, RendererHost};
use aeris_ipc::DocId;
use aeris_platform::x11::Window;
use aeris_platform::{Event, Key};
use std::process::ExitCode;

struct Page {
    /// Document URL (local file or loopback http/https while the online gate is closed).
    target: aeris_net::Url,
    /// Final URL of the loaded document (after redirects).
    doc_url: aeris_net::Url,
    policy: aeris_net::Policy,
    fonts: aeris_text::SystemFonts,
    host: Option<RendererHost>,
    epoch: u32,
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    status: String,
    /// The current frame comes from the renderer (input can be forwarded); false for
    /// browser-internal pages.
    live: bool,
    width: u32,
}

/// DOM `key`/`code` values (UI Events KeyboardEvent) for an X keysym; None if unmapped.
fn dom_key(k: Key) -> Option<(String, String)> {
    let sym = match k {
        Key::Escape => 0xff1b,
        Key::Up => 0xff52,
        Key::Down => 0xff54,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::Space => 0x20,
        Key::Q => 0x71,
        Key::R => 0x72,
        Key::Other(s) => s,
    };
    let named = |k: &str| Some((k.to_string(), k.to_string()));
    match sym {
        0xff0d => named("Enter"),
        0xff08 => named("Backspace"),
        0xff09 => named("Tab"),
        0xff1b => named("Escape"),
        0xffff => named("Delete"),
        0xff51 => named("ArrowLeft"),
        0xff52 => named("ArrowUp"),
        0xff53 => named("ArrowRight"),
        0xff54 => named("ArrowDown"),
        0xff50 => named("Home"),
        0xff57 => named("End"),
        0xff55 => named("PageUp"),
        0xff56 => named("PageDown"),
        0xffe1 => Some(("Shift".into(), "ShiftLeft".into())),
        0xffe2 => Some(("Shift".into(), "ShiftRight".into())),
        0xffe3 => Some(("Control".into(), "ControlLeft".into())),
        0xffe4 => Some(("Control".into(), "ControlRight".into())),
        0xffe9 => Some(("Alt".into(), "AltLeft".into())),
        0xffea => Some(("Alt".into(), "AltRight".into())),
        0xffbe..=0xffc9 => named(&format!("F{}", sym - 0xffbe + 1)),
        0x20 => Some((" ".into(), "Space".into())),
        0x21..=0xff => {
            let c = char::from_u32(sym)?;
            let code = if c.is_ascii_alphabetic() {
                format!("Key{}", c.to_ascii_uppercase())
            } else if c.is_ascii_digit() {
                format!("Digit{c}")
            } else {
                String::new()
            };
            Some((c.to_string(), code))
        }
        // Unicode keysyms (0x01000000 + code point).
        0x0100_0100..=0x0110_ffff => Some((
            char::from_u32(sym - 0x0100_0000)?.to_string(),
            String::new(),
        )),
        _ => None,
    }
}

/// The navigation target: a URL (http/https/file/data) or a local path.
fn target_of(arg: &str) -> Result<(aeris_net::Url, aeris_net::Policy), String> {
    let url = match aeris_net::parse_url(arg, None) {
        Ok(u) if matches!(u.scheme(), "http" | "https" | "file" | "data") => u,
        _ => aeris_net::file_url_for(std::path::Path::new(arg))
            .map_err(|e| format!("cannot open {arg}: {e}"))?,
    };
    let mut policy = aeris_net::Policy {
        max_body_bytes: 16 << 20,
        ..aeris_net::Policy::default()
    };
    if url.scheme() == "file" {
        // A local document may load files from its own directory (and below) only.
        let p = url
            .to_file_path()
            .map_err(|_| format!("not a local file URL: {url}"))?;
        policy.file_root = p.parent().map(|d| d.to_path_buf());
    }
    Ok((url, policy))
}

/// Fetch the top-level document: (final URL, HTML text).
fn fetch_document(
    url: &aeris_net::Url,
    policy: &aeris_net::Policy,
) -> Result<(aeris_net::Url, String), String> {
    let r = aeris_net::fetch(url, policy).map_err(|e| e.to_string())?;
    if !r.ok() {
        return Err(format!(
            "The server answered with HTTP status {}.",
            r.status
        ));
    }
    let (mime, charset) = r.mime();
    if !matches!(mime.as_str(), "text/html" | "" | "application/octet-stream") {
        return Err(format!("Content of type {mime} cannot be displayed yet."));
    }
    if charset
        .as_deref()
        .is_some_and(|c| c != "utf-8" && c != "us-ascii")
    {
        return Err(format!(
            "Text encoding {} is not supported yet (UTF-8 only).",
            charset.unwrap()
        ));
    }
    let html = String::from_utf8(r.body).map_err(|_| {
        "The document is not valid UTF-8 (other encodings are not supported yet).".to_string()
    })?;
    Ok((r.url, html))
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
        self.live = false;
        self.raster(&dl)
    }

    fn show(&mut self, frame: aeris_content::Frame) -> Result<(), String> {
        for u in &frame.unsupported {
            eprintln!("unsupported: {u}");
        }
        // Console output is page content: printed only when the user opts in.
        if std::env::var_os("AERIS_DEVTOOLS_CONSOLE").is_some() {
            for c in &frame.console {
                eprintln!("[console] {c}");
            }
        }
        self.live = true;
        self.raster(&frame.list)
    }

    fn failed(&mut self, e: HostError, width: u32, height: u32) -> Result<(), String> {
        match e {
            HostError::Load(m) => {
                let page = internal_page("This page uses unsupported features", &m);
                self.render_internal(&page, width, height)
            }
            e => {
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

    /// Forward a user input event to the page. Returns true if a new frame was shown.
    fn input(&mut self, ev: aeris_ipc::InputEvent, height: u32) -> Result<bool, String> {
        if !self.live || self.host.as_ref().is_none_or(|h| !h.is_alive()) {
            return Ok(false);
        }
        let width = self.width;
        let fetcher = aeris_content::NetFetcher {
            policy: self.policy.clone(),
            document: self.doc_url.clone(),
        };
        let host = self.host.as_mut().unwrap();
        match host.input_with(
            &self.fonts.source,
            &fetcher,
            DocId(1),
            self.epoch,
            width,
            ev,
        ) {
            Ok(frame) => self.show(frame).map(|_| true),
            Err(e) => self.failed(e, width, height).map(|_| true),
        }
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
        self.width = width;
        // Navigation: the browser process fetches the document (renderers have no network).
        let (url, html) = match fetch_document(&self.target, &self.policy) {
            Ok(x) => x,
            Err(m) => {
                // The URL is user input, not page content: safe to report locally.
                eprintln!("navigation failed: {m}");
                let page = internal_page("This page could not be loaded", &m);
                return self.render_internal(&page, width, height);
            }
        };
        self.doc_url = url.clone();
        let fetcher = aeris_content::NetFetcher {
            policy: self.policy.clone(),
            document: url.clone(),
        };
        let host = self.host.as_mut().unwrap();
        match host.load_with(
            &self.fonts.source,
            &fetcher,
            DocId(1),
            self.epoch,
            url.as_str(),
            &html,
            width,
            height,
        ) {
            Ok(frame) => self.show(frame),
            Err(e) => self.failed(e, width, height),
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
    let mut click: Option<(i16, i16)> = None;
    let (smoke, file) = match args.as_slice() {
        [f] => (false, f.clone()),
        [s, f] if s == "--smoke" => (true, f.clone()),
        [s, f, x, y] if s == "--smoke-click" => match (x.parse(), y.parse()) {
            (Ok(x), Ok(y)) => {
                click = Some((x, y));
                (false, f.clone())
            }
            _ => {
                eprintln!("usage: aeris-desktop --smoke-click <file.html> <x> <y>");
                return ExitCode::from(2);
            }
        },
        _ => {
            eprintln!("usage: aeris-desktop [--smoke | --smoke-click] <file.html | http://localhost/...> [x y]");
            return ExitCode::from(2);
        }
    };
    // --smoke-click state: the first presented frame, and whether the click was sent.
    let mut first_frame: Option<Vec<u8>> = None;
    let mut click_sent = false;
    let (target, policy) = match target_of(&file) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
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
        doc_url: target.clone(),
        target,
        policy,
        fonts,
        host: None,
        epoch: 0,
        rgba: vec![],
        w: 0,
        h: 0,
        status: String::new(),
        live: false,
        width: ww,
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
        // Keys and buttons go to the page first (as DOM events); scrolling stays a
        // browser action. Default-action cancellation (preventDefault) is not honored yet.
        let forwarded = match &ev {
            Event::Button { down, button, x, y } => Some(aeris_ipc::InputEvent::from_button(
                *down,
                *button,
                *x as f32,
                (*y + scroll as i32) as f32,
            )),
            Event::Key(k) | Event::KeyRelease(k) if !matches!(k, Key::Escape) => {
                dom_key(*k).map(|(key, code)| aeris_ipc::InputEvent::Key {
                    down: matches!(ev, Event::Key(_)),
                    key,
                    code,
                })
            }
            _ => None,
        };
        if let Some(fe) = forwarded {
            match page.input(fe, wh) {
                Ok(shown) => redraw |= shown,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(3);
                }
            }
            scroll = scroll.min(page.h.saturating_sub(wh));
        }
        match ev {
            Event::Close | Event::Key(Key::Escape) => return ExitCode::SUCCESS,
            Event::Button { .. } | Event::KeyRelease(_) => {}
            Event::Expose => redraw = true,
            Event::Resized { width, height } => {
                (ww, wh) = (width.max(1), height.max(1));
                rerender = true;
            }
            Event::Key(Key::Other(0xffc2)) => rerender = true, // F5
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
            if let Some((cx, cy)) = click {
                match &first_frame {
                    None => {
                        first_frame = Some(img.clone());
                        if !click_sent {
                            click_sent = true;
                            let r = win
                                .send_test_button(true, 1, cx, cy)
                                .and_then(|_| win.send_test_button(false, 1, cx, cy));
                            if let Err(e) = r {
                                eprintln!("smoke-click: SendEvent failed: {e:?}");
                                return ExitCode::from(6);
                            }
                        }
                    }
                    Some(before) if matches!(ev, Event::Button { down: false, .. }) => {
                        let changed = before
                            .chunks(4)
                            .zip(img.chunks(4))
                            .filter(|(a, b)| a[..3] != b[..3])
                            .count();
                        println!(
                            "smoke-click: {} pixels changed after click at ({cx}, {cy})",
                            changed
                        );
                        return if changed > 0 {
                            println!("smoke-click: PASS");
                            ExitCode::SUCCESS
                        } else {
                            println!("smoke-click: FAIL");
                            ExitCode::from(6)
                        };
                    }
                    Some(_) => {}
                }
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
