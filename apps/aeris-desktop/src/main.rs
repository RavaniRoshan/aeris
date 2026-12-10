//! Aeris desktop (browser process, X11). Tabs, an address bar with origin display, and
//! back/forward history around sandboxed renderer processes (one per tab, ADR 0005/0006).
//! This process fetches documents and subresources (ADR 0010; loopback only while the online
//! gate is closed) and rasterizes validated display lists. Page scripts run in the renderer;
//! clicks and keys in the page area are forwarded to the page as DOM events.
//!
//! aeris-desktop [file.html | URL]    interactive. Keys: Ctrl+L address bar, Enter go, Esc cancel;
//!                                    Ctrl+T new tab, Ctrl+W close tab, Ctrl+Tab / Ctrl+Shift+Tab
//!                                    switch; Alt+Left/Right back/forward; F5 reload; Ctrl+Q
//!                                    quit; wheel, arrows, PgUp/PgDn, Space, Home/End scroll.
//! aeris-desktop --smoke <file.html>  open, present, read pixels back from the server and compare
//! aeris-desktop --smoke-click <file.html> <x> <y>
//!                                    present, deliver a click at page coordinates (x, y) through
//!                                    the X server and check that the page re-rendered differently
//! aeris-desktop --smoke-hover <file.html> <x> <y>
//!                                    same, with pointer motion (`:hover`) instead of a click
mod browser;
mod ui;

use aeris_platform::x11::Window;
use aeris_platform::Event;
use browser::{Browser, ChromeHit, Tab};
use std::process::ExitCode;
use ui::CHROME_H;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--type=renderer") {
        aeris_content::renderer_main();
    }
    if args.first().map(String::as_str) == Some("--smoke-governor") {
        return smoke_governor(args.get(1).map(String::as_str).unwrap_or(""));
    }
    let mut click: Option<(i16, i16)> = None;
    let hover = args.first().map(String::as_str) == Some("--smoke-hover");
    let (smoke, target) = match args.as_slice() {
        [] => (false, None),
        [f] => (false, Some(f.clone())),
        [s, f] if s == "--smoke" => (true, Some(f.clone())),
        [s, f, x, y] if s == "--smoke-click" || s == "--smoke-hover" => {
            match (x.parse(), y.parse()) {
                (Ok(x), Ok(y)) => {
                    click = Some((x, y));
                    (false, Some(f.clone()))
                }
                _ => {
                    eprintln!(
                        "usage: aeris-desktop --smoke-click|--smoke-hover <file.html> <x> <y>"
                    );
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!("usage: aeris-desktop [--smoke | --smoke-click] [file.html | URL] [x y]");
            return ExitCode::from(2);
        }
    };
    let fonts = match aeris_text::SystemFonts::load() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e:?}");
            return ExitCode::from(4);
        }
    };
    let mut b = Browser::new(fonts, 800, 600);
    b.load_profile_lists();
    if let Some(t) = &target {
        match ui::resolve_input(t) {
            Ok(u) => b.tab().navigate(u),
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        b.editing = Some((String::new(), true));
    }
    if let Err(e) = b.load_active() {
        eprintln!("error: {e}");
        return ExitCode::from(3);
    }
    let name = target.as_deref().unwrap_or("new tab");
    let mut win = match Window::open(
        &format!(
            "Aeris (offline prototype) - {}",
            name.rsplit('/').next().unwrap_or(name)
        ),
        b.ww,
        b.wh,
    ) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("error: cannot open window: {e:?}");
            return ExitCode::from(5);
        }
    };
    // --smoke-click state: the first presented frame, and whether the click was sent.
    let mut first_frame: Option<Vec<u8>> = None;
    let mut click_sent = false;
    let mut pointer_in_page = false;
    let step = 40;
    loop {
        // Wake up every 2 s for the resource governor when idle.
        let ev = match win.next_event_timeout(2000) {
            Ok(Some(e)) => e,
            Ok(None) => {
                if b.tick() {
                    if let Ok(img) = b.compose() {
                        let (ww, wh) = (b.ww, b.wh);
                        let _ = win.present(&img, ww, wh);
                    }
                }
                continue;
            }
            Err(e) => {
                eprintln!("error: {e:?}");
                return ExitCode::from(5);
            }
        };
        if matches!(
            ev,
            Event::Button { .. } | Event::Key(_) | Event::Scroll { .. }
        ) {
            b.touch();
        }
        let mods = win.modifiers();
        let page_h = b.page_h();
        let mut redraw = false;
        let mut reload = false;
        match &ev {
            Event::Close => return ExitCode::SUCCESS,
            Event::Expose => redraw = true,
            Event::Resized { width, height } => {
                (b.ww, b.wh) = ((*width).max(1), (*height).max(CHROME_H + 1));
                reload = true;
            }
            Event::Button { down, button, x, y } if (*y as u32) < CHROME_H => {
                if *down && *button == 1 {
                    match b.hit_chrome(*x, *y) {
                        ChromeHit::Tab(i) if i < b.tabs.len() => {
                            b.editing = None;
                            if let Err(e) = b.activate(i) {
                                eprintln!("error: {e}");
                            }
                        }
                        ChromeHit::NewTab => {
                            b.tabs.push(Tab::new());
                            b.active = b.tabs.len() - 1;
                            b.editing = Some((String::new(), true));
                            reload = true;
                        }
                        ChromeHit::Back if b.tab().can_back() => {
                            b.tab().pos -= 1;
                            reload = true;
                        }
                        ChromeHit::Forward if b.tab().can_forward() => {
                            b.tab().pos += 1;
                            reload = true;
                        }
                        ChromeHit::Reload => reload = true,
                        ChromeHit::Address => {
                            let cur = b.tab().current().map(|u| u.to_string()).unwrap_or_default();
                            b.editing = Some((cur, true));
                        }
                        _ => {}
                    }
                    b.invalidate_chrome();
                    redraw = true;
                }
            }
            Event::Button { down, button, x, y } => {
                let scroll = b.tabs[b.active].scroll;
                let pe = aeris_ipc::InputEvent::from_button(
                    *down,
                    *button,
                    *x as f32,
                    (*y as u32 - CHROME_H + scroll) as f32,
                );
                if *down {
                    b.editing = None;
                    b.invalidate_chrome();
                    redraw = true;
                }
                let fonts = &b.fonts;
                let net = b.net.clone();
                let t = &mut b.tabs[b.active];
                match t.input(fonts, &net, pe, page_h) {
                    Ok(shown) => redraw |= shown,
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::from(3);
                    }
                }
                if let Err(e) = b.follow_pending() {
                    eprintln!("error: {e}");
                    return ExitCode::from(3);
                }
                b.invalidate_chrome();
            }
            Event::Key(k) => {
                let sym = ui::keysym(*k);
                if mods.ctrl {
                    match sym {
                        0x71 | 0x51 => return ExitCode::SUCCESS, // Ctrl+Q
                        0x74 | 0x54 => {
                            b.tabs.push(Tab::new());
                            b.active = b.tabs.len() - 1;
                            b.editing = Some((String::new(), true));
                            reload = true;
                        }
                        0x77 | 0x57 => {
                            if mods.shift {
                                // Ctrl+Shift+T: restore closed tab.
                                if b.restore_closed_tab() {
                                    b.editing = None;
                                    reload = true;
                                }
                            } else if !b.close_active_tab() {
                                return ExitCode::SUCCESS;
                            } else {
                                b.editing = None;
                                if let Err(e) = b.activate(b.active) {
                                    eprintln!("error: {e}");
                                }
                                redraw = true;
                            }
                        }
                        0xff09 | 0xfe20 => {
                            let n = b.tabs.len();
                            let next = if mods.shift || sym == 0xfe20 {
                                (b.active + n - 1) % n
                            } else {
                                (b.active + 1) % n
                            };
                            b.editing = None;
                            if let Err(e) = b.activate(next) {
                                eprintln!("error: {e}");
                            }
                            redraw = true;
                        }
                        0x6c | 0x4c => {
                            let cur = b.tab().current().map(|u| u.to_string()).unwrap_or_default();
                            b.editing = Some((cur, true));
                            redraw = true;
                        }
                        0x72 | 0x52 => reload = true, // Ctrl+R
                        0x66 | 0x46 => {
                            // Ctrl+F: find-in-page is not implemented; focus the
                            // address bar so the input is never lost silently.
                            let cur = b.tab().current().map(|u| u.to_string()).unwrap_or_default();
                            b.editing = Some((cur, true));
                            redraw = true;
                        }
                        0x64 | 0x44 => {
                            // Ctrl+D: bookmark toggle (persisted in profile).
                            if let Some(u) = b.tab().current().cloned() {
                                b.bookmark_toggle(&u);
                            }
                            redraw = true;
                        }
                        0x31..=0x38 => {
                            // Ctrl+1..Ctrl+8: select tab.
                            let idx = (sym - 0x31) as usize;
                            if idx < b.tabs.len() {
                                b.editing = None;
                                if let Err(e) = b.activate(idx) {
                                    eprintln!("error: {e}");
                                }
                                redraw = true;
                            }
                        }
                        0x39 => {
                            // Ctrl+9: last tab.
                            let idx = b.tabs.len() - 1;
                            b.editing = None;
                            if let Err(e) = b.activate(idx) {
                                eprintln!("error: {e}");
                            }
                            redraw = true;
                        }
                        0x2b | 0x3d => {
                            // Ctrl+= / Ctrl++ (zoom in): scale page raster.
                            b.tab_mut().zoom = (b.tab().zoom * 1.2).min(3.0);
                            reload = true;
                        }
                        0x2d => {
                            // Ctrl+- (zoom out).
                            b.tab_mut().zoom = (b.tab().zoom / 1.2).max(0.33);
                            reload = true;
                        }
                        0x30 => {
                            // Ctrl+0 (reset zoom).
                            b.tab_mut().zoom = 1.0;
                            reload = true;
                        }
                        0x6a | 0x4a => {
                            // Ctrl+J: downloads page (internal).
                            b.tab_mut()
                                .navigate(aeris_net::parse_url("about:downloads", None).unwrap());
                            reload = true;
                        }
                        0x68 | 0x48 => {
                            // Ctrl+H: history page (internal).
                            b.tab_mut()
                                .navigate(aeris_net::parse_url("about:history", None).unwrap());
                            reload = true;
                        }
                        _ => {}
                    }
                    b.invalidate_chrome();
                } else if mods.alt && (sym == 0xff51 || sym == 0xff53) {
                    if sym == 0xff51 && b.tab().can_back() {
                        b.tab().pos -= 1;
                        reload = true;
                    } else if sym == 0xff53 && b.tab().can_forward() {
                        b.tab().pos += 1;
                        reload = true;
                    }
                } else if sym == 0xffc2 {
                    reload = true; // F5
                } else if let Some((text, fresh)) = b.editing.as_mut() {
                    match sym {
                        0xff1b => b.editing = None,
                        0xff0d => {
                            let input = text.clone();
                            b.editing = None;
                            match ui::resolve_input(&input) {
                                Ok(u) => {
                                    b.tab().navigate(u);
                                    reload = true;
                                }
                                Err(m) => {
                                    let fonts = &b.fonts;
                                    let (w, h) = (b.ww, page_h);
                                    let t = &mut b.tabs[b.active];
                                    let html = ui::internal_page("Cannot open this address", &m);
                                    if let Ok((_, lay)) =
                                        browser::internal_layout(&html, fonts, w, h)
                                    {
                                        if let Ok(s) = browser::raster(
                                            &aeris_layout::display_list(&lay),
                                            fonts,
                                            None,
                                        ) {
                                            t.surface = s;
                                            t.live = false;
                                        }
                                    }
                                }
                            }
                        }
                        0xff08 => {
                            if *fresh {
                                text.clear();
                            } else {
                                text.pop();
                            }
                            *fresh = false;
                        }
                        _ => {
                            if let Some(c) = ui::typed_char(*k) {
                                if *fresh {
                                    text.clear();
                                    *fresh = false;
                                }
                                if text.len() < 2048 {
                                    text.push(c);
                                }
                            }
                        }
                    }
                    b.invalidate_chrome();
                    redraw = true;
                } else {
                    // Page keys: forwarded as DOM events; scrolling stays a browser action
                    // (preventDefault is not honored yet).
                    if let Some((key, code)) = ui::dom_key(*k) {
                        let fonts = &b.fonts;
                        let net = b.net.clone();
                        let t = &mut b.tabs[b.active];
                        let ev = aeris_ipc::InputEvent::Key {
                            down: true,
                            key,
                            code,
                        };
                        match t.input(fonts, &net, ev, page_h) {
                            Ok(shown) => redraw |= shown,
                            Err(e) => {
                                eprintln!("error: {e}");
                                return ExitCode::from(3);
                            }
                        }
                        if let Err(e) = b.follow_pending() {
                            eprintln!("error: {e}");
                            return ExitCode::from(3);
                        }
                        b.invalidate_chrome();
                    }
                    let t = &mut b.tabs[b.active];
                    let max_scroll = t.surface.h.saturating_sub(page_h);
                    let s0 = t.scroll;
                    t.scroll = match sym {
                        0xff54 => (t.scroll + step).min(max_scroll),
                        0xff52 => t.scroll.saturating_sub(step),
                        0xff56 | 0x20 => (t.scroll + page_h * 9 / 10).min(max_scroll),
                        0xff55 => t.scroll.saturating_sub(page_h * 9 / 10),
                        0xff50 => 0,
                        0xff57 => max_scroll,
                        _ => t.scroll,
                    };
                    redraw |= s0 != t.scroll;
                }
            }
            Event::KeyRelease(k) => {
                if b.editing.is_none() && !mods.ctrl && !mods.alt {
                    if let Some((key, code)) = ui::dom_key(*k) {
                        let fonts = &b.fonts;
                        let net = b.net.clone();
                        let t = &mut b.tabs[b.active];
                        let ev = aeris_ipc::InputEvent::Key {
                            down: false,
                            key,
                            code,
                        };
                        match t.input(fonts, &net, ev, page_h) {
                            Ok(shown) => redraw |= shown,
                            Err(e) => {
                                eprintln!("error: {e}");
                                return ExitCode::from(3);
                            }
                        }
                    }
                }
            }
            Event::Motion { x, y } if (*y as u32) >= CHROME_H || pointer_in_page => {
                // Pointer over the page (document coordinates), or leaving it for the chrome.
                let inside = *y >= CHROME_H as i32;
                pointer_in_page = inside;
                let scroll = b.tabs[b.active].scroll as i32;
                let (px, py) = if inside {
                    (*x as f32, (*y - CHROME_H as i32 + scroll) as f32)
                } else {
                    (-1.0, -1.0)
                };
                if let Some(code) = page_move(&mut b, px, py, page_h, &mut redraw) {
                    return code;
                }
            }
            Event::Motion { .. } => {}
            Event::PointerLeave => {
                if pointer_in_page {
                    pointer_in_page = false;
                    if let Some(code) = page_move(&mut b, -1.0, -1.0, page_h, &mut redraw) {
                        return code;
                    }
                }
            }
            Event::Scroll { down } => {
                let t = &mut b.tabs[b.active];
                let max_scroll = t.surface.h.saturating_sub(page_h);
                t.scroll = if *down {
                    (t.scroll + step).min(max_scroll)
                } else {
                    t.scroll.saturating_sub(step)
                };
                redraw = true;
            }
        }
        let probe_done = if hover {
            matches!(ev, Event::Motion { .. })
        } else {
            matches!(ev, Event::Button { down: false, .. })
        };
        if click.is_some() && probe_done {
            redraw = true; // --smoke-click evaluates after the release even without a new frame
        }
        if reload {
            if let Err(e) = b.load_active() {
                eprintln!("error: {e}");
                return ExitCode::from(3);
            }
            let ph = b.page_h();
            let t = b.tab();
            t.scroll = t.scroll.min(t.surface.h.saturating_sub(ph));
            redraw = true;
        }
        // Report user scrolling (keys, wheel, restore) to the page: fires `scroll` there.
        {
            let fonts = &b.fonts;
            let net = b.net.clone();
            let t = &mut b.tabs[b.active];
            match t.sync_scroll(fonts, &net, page_h) {
                Ok(shown) => redraw |= shown,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(3);
                }
            }
        }
        if redraw {
            let img = match b.compose() {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(3);
                }
            };
            let (ww, wh) = (b.ww, b.wh);
            if let Err(e) = win.present(&img, ww, wh) {
                eprintln!("error: {e:?}");
                return ExitCode::from(5);
            }
            let status = b.tabs[b.active].status.clone();
            if smoke {
                println!("smoke: {status}");
                return smoke_check(&mut win, &img, ww, wh, &status);
            }
            if let Some((cx, cy)) = click {
                match &first_frame {
                    None => {
                        first_frame = Some(img.clone());
                        if !click_sent {
                            click_sent = true;
                            let wy = cy + CHROME_H as i16;
                            let r = if hover {
                                win.send_test_motion(cx, wy)
                            } else {
                                win.send_test_button(true, 1, cx, wy)
                                    .and_then(|_| win.send_test_button(false, 1, cx, wy))
                            };
                            if let Err(e) = r {
                                eprintln!("smoke-click: SendEvent failed: {e:?}");
                                return ExitCode::from(6);
                            }
                        }
                    }
                    Some(before) if probe_done => {
                        let changed = before
                            .chunks(4)
                            .zip(img.chunks(4))
                            .filter(|(a, b)| a[..3] != b[..3])
                            .count();
                        println!(
                            "smoke-click: {changed} pixels changed after {} at ({cx}, {cy})",
                            if hover { "pointer motion" } else { "click" }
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

/// Governor smoke test (no window): three tabs with real renderers, simulated critical
/// pressure; background tabs must hibernate (renderer processes gone), the foreground tab
/// and a tab with edited forms must not, and a hibernated tab must restore on activation.
fn smoke_governor(file: &str) -> ExitCode {
    let fonts = match aeris_text::SystemFonts::load() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e:?}");
            return ExitCode::from(4);
        }
    };
    let mut b = Browser::new(fonts, 800, 600);
    let url = match ui::resolve_input(file) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    };
    b.tabs = vec![Tab::new(), Tab::new(), Tab::new()];
    for i in 0..3 {
        b.active = i;
        b.tab().navigate(url.clone());
        if let Err(e) = b.load_active() {
            eprintln!("error: {e}");
            return ExitCode::from(3);
        }
    }
    b.active = 0;
    b.tabs[2].edited = true; // simulated unsaved form input
    let pids: Vec<Option<u32>> = b.tabs.iter().map(|t| t.pid()).collect();
    b.governor.cfg.warm_after_ms = 0;
    b.governor.cfg.hibernate_after_ms = 0;
    b.simulate_pressure = Some(aeris_governor::PressureLevel::Critical);
    b.tick();
    let after: Vec<Option<u32>> = b.tabs.iter().map(|t| t.pid()).collect();
    let gone = |pid: Option<u32>| {
        pid.is_some_and(|p| !std::path::Path::new(&format!("/proc/{p}")).exists())
    };
    println!("smoke-governor: pids before {pids:?} after {after:?}");
    for l in &b.journal {
        println!("smoke-governor: journal {l}");
    }
    let ok_fg = after[0].is_some();
    let ok_bg = after[1].is_none() && gone(pids[1]);
    let ok_protected = after[2].is_some();
    if let Err(e) = b.activate(1) {
        eprintln!("error: {e}");
        return ExitCode::from(3);
    }
    let restored = b.tabs[1].pid().is_some() && !b.tabs[1].surface.rgba.is_empty();
    println!(
        "smoke-governor: restored tab pid {:?} surface {} lifecycle {:?} live {}",
        b.tabs[1].pid(),
        b.tabs[1].surface.rgba.len(),
        b.tabs[1].lifecycle,
        b.tabs[1].live
    );
    println!("smoke-governor: foreground kept {ok_fg}, background hibernated {ok_bg}, protected kept {ok_protected}, restored {restored}");
    if ok_fg && ok_bg && ok_protected && restored {
        println!("smoke-governor: PASS");
        ExitCode::SUCCESS
    } else {
        println!("smoke-governor: FAIL");
        ExitCode::from(6)
    }
}

/// Forward pointer motion to the active page; `Some(code)` on a fatal error.
fn page_move(b: &mut Browser, x: f32, y: f32, page_h: u32, redraw: &mut bool) -> Option<ExitCode> {
    let fonts = &b.fonts;
    let net = b.net.clone();
    let t = &mut b.tabs[b.active];
    match t.input(
        fonts,
        &net,
        aeris_ipc::InputEvent::MouseMove { x, y },
        page_h,
    ) {
        Ok(shown) => *redraw |= shown,
        Err(e) => {
            eprintln!("error: {e}");
            return Some(ExitCode::from(3));
        }
    }
    if let Err(e) = b.follow_pending() {
        eprintln!("error: {e}");
        return Some(ExitCode::from(3));
    }
    None
}
